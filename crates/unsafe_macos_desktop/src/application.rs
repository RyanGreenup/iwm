use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use objc2::rc::{Retained, autoreleasepool};
use objc2_app_kit::{
    NSApplicationActivationOptions, NSApplicationActivationPolicy, NSRunningApplication,
    NSWorkspace,
};
use objc2_application_services::{AXError, AXIsProcessTrusted, AXUIElement};
use objc2_core_foundation::CFRetained;
use thiserror::Error;

use crate::{
    Application, FocusPulse, QuartzWindow, Snapshot, Window, WindowAction, WindowId,
    WindowInterface, accessibility, pulse, quartz_windows,
};

#[derive(Debug, Error)]
pub enum WindowError {
    #[error("enable Accessibility access for this app in System Settings")]
    AccessibilityDenied,
    #[error("no graphical desktop is available; log in to macOS and run iwm from that session")]
    NoDesktop,
    #[error("window {0:?} is no longer tracked")]
    UnknownWindow(WindowId),
    #[error("macOS rejected activation for window {0:?}")]
    ActivationRejected(WindowId),
    #[error("macOS did not confirm keyboard focus for window {0:?}")]
    FocusNotConfirmed(WindowId),
    #[error("no window has keyboard focus")]
    NoFocusedWindow,
    #[error("macOS did not report a frame for window {0:?}")]
    NoWindowFrame(WindowId),
    #[error("macOS did not confirm the change to the minimized state of window {0:?}")]
    MinimizeNotConfirmed(WindowId),
    #[error("the main thread did not respond to the display query within one second")]
    ScreenQueryTimeout,
    #[error("could not read the focused window's frame")]
    NoFocusedFrame,
    #[error("macOS Accessibility returned error {0}")]
    Accessibility(i32),
}

impl From<AXError> for WindowError {
    fn from(error: AXError) -> Self {
        if error == AXError::APIDisabled {
            Self::AccessibilityDenied
        } else {
            Self::Accessibility(error.0)
        }
    }
}

/// An application that owns a normal window. A scan reads this once, because each
/// read from `NSRunningApplication` costs a request to Launch Services.
#[derive(Clone)]
struct Owner {
    app: Retained<NSRunningApplication>,
    element: CFRetained<AXUIElement>,
    info: Application,
}

impl Owner {
    /// `None` for a process that is not an application or that cannot own windows.
    fn read(pid: i32) -> Option<Self> {
        let app = NSRunningApplication::runningApplicationWithProcessIdentifier(pid)?;
        let policy = app.activationPolicy();
        if policy == NSApplicationActivationPolicy::Prohibited || app.isTerminated() {
            return None;
        }
        let info = Application {
            pid,
            name: app.localizedName().map(|s| s.to_string()),
            bundle_id: app.bundleIdentifier().map(|s| s.to_string()),
            bundle_path: app.bundleURL().and_then(|s| s.to_file_path()),
            executable_path: app.executableURL().and_then(|s| s.to_file_path()),
            launched_at_unix_seconds: app.launchDate().map(|d| d.timeIntervalSince1970()),
            architecture: app.executableArchitecture(),
            activation_policy: policy.0,
            active: app.isActive(),
            hidden: app.isHidden(),
            finished_launching: app.isFinishedLaunching(),
            owns_menu_bar: app.ownsMenuBar(),
        };
        Some(Self {
            app,
            element: accessibility::application(pid),
            info,
        })
    }
}

#[derive(Clone)]
struct Tracked {
    id: WindowId,
    pid: i32,
    app: Retained<NSRunningApplication>,
    owner: CFRetained<AXUIElement>,
    element: CFRetained<AXUIElement>,
    /// The last observation. A later scan reads only what can change.
    window: Option<Window>,
}

impl Tracked {
    fn set_minimized(&self, target: bool) -> Result<(), WindowError> {
        if self.request_minimized(target)? {
            self.confirm_minimized(target)?;
        }
        Ok(())
    }

    /// Ask for the state without waiting. Return whether the app can confirm the change.
    fn request_minimized(&self, target: bool) -> Result<bool, WindowError> {
        let current = match accessibility::minimized(&self.element) {
            Ok(current) => current,
            // An app that animates another window does not answer. Ask again while confirming.
            Err(AXError::CannotComplete) => return Ok(true),
            Err(error) => return Err(error.into()),
        };
        if current == Some(target) || (current.is_none() && !target) {
            return Ok(false);
        }
        match accessibility::perform(&self.element, WindowAction::Minimize(target)) {
            Ok(()) | Err(AXError::CannotComplete) => {}
            Err(error) => return Err(error.into()),
        }
        // Some windows expose only the minimize button, with no state to poll.
        Ok(current.is_some())
    }

    fn confirm_minimized(&self, target: bool) -> Result<(), WindowError> {
        confirm_all(&mut [(self, target, Ok(true))]);
        if self.has_minimized(target) {
            Ok(())
        } else {
            Err(WindowError::MinimizeNotConfirmed(self.id))
        }
    }

    fn has_minimized(&self, target: bool) -> bool {
        accessibility::minimized(&self.element).ok().flatten() == Some(target)
    }
}

/// One window, its wanted minimized state and whether the app still has to confirm it.
type MinimizeRequest<'a> = (&'a Tracked, bool, Result<bool, WindowError>);

/// Wait until every confirmable request shows its state, or mark it as not confirmed.
/// An app that animates one window can drop the request for the next one and
/// answers nothing meanwhile, so check the windows in turn and repeat the requests.
fn confirm_all(requests: &mut [MinimizeRequest<'_>]) {
    const REPEAT: Duration = Duration::from_millis(400);
    let deadline = Instant::now() + Duration::from_secs(6);
    let mut repeat_at = Instant::now() + REPEAT;
    loop {
        let repeat = Instant::now() >= repeat_at;
        let mut waiting = false;
        for (window, target, pending) in requests.iter_mut() {
            if !matches!(pending, Ok(true)) {
                continue;
            }
            if window.has_minimized(*target) {
                *pending = Ok(false);
            } else if Instant::now() >= deadline {
                *pending = Err(WindowError::MinimizeNotConfirmed(window.id));
            } else {
                waiting = true;
                if repeat {
                    let _ =
                        accessibility::perform(&window.element, WindowAction::Minimize(*target));
                }
            }
        }
        if !waiting {
            return;
        }
        if repeat {
            repeat_at = Instant::now() + REPEAT;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn confirm(
    timeout: Duration,
    error: WindowError,
    mut observed: impl FnMut() -> Result<bool, AXError>,
) -> Result<(), WindowError> {
    let deadline = Instant::now() + timeout;
    while !observed()? {
        let remaining = deadline.saturating_duration_since(Instant::now());
        std::thread::sleep(remaining.min(Duration::from_millis(10)));
        if Instant::now() >= deadline {
            return Err(error);
        }
    }
    Ok(())
}

/// Keep one instance across snapshots. AX identity survives moves and title changes.
#[derive(Default)]
pub struct Desktop {
    tracked: Vec<Tracked>,
    owners: Vec<Owner>,
    /// Processes that are not applications with windows, each with its count of
    /// normal windows. A new count can mean a new activation policy.
    ignored: Vec<(i32, usize)>,
}

impl std::fmt::Debug for Desktop {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Desktop")
            .field("windows", &self.tracked.len())
            .field("owners", &self.owners.len())
            .field("ignored", &self.ignored)
            .finish()
    }
}

/// Read a window. With an `earlier` observation, read only what can change.
fn observe(
    earlier: Option<&Window>,
    element: &AXUIElement,
    id: WindowId,
    pid: i32,
    focused: Option<bool>,
    app_focused: Option<bool>,
) -> Result<Window, AXError> {
    if let Some(earlier) = earlier
        && let Some(window) = accessibility::refresh(element, earlier)?
    {
        return Ok(Window {
            focused,
            app_focused,
            ..window
        });
    }
    accessibility::window(element, id, pid, focused, app_focused)
}

/// The owner of each normal window, sorted. Only such a process can have an AX
/// window, and a helper process without one can block an AX read until it times out.
fn window_owners(records: &[QuartzWindow]) -> Vec<i32> {
    let mut pids: Vec<_> = records
        .iter()
        .filter(|w| w.layer == 0 && w.pid > 0 && w.pid.cast_unsigned() != std::process::id())
        .map(|w| w.pid)
        .collect();
    pids.sort_unstable();
    pids
}

fn require_accessibility() -> Result<(), WindowError> {
    // SAFETY: This query takes no arguments and never requests permission.
    if unsafe { AXIsProcessTrusted() } {
        Ok(())
    } else {
        Err(WindowError::AccessibilityDenied)
    }
}

impl Desktop {
    /// Read other applications' windows. Run outside the event tap callback.
    ///
    /// # Errors
    /// Returns an error if this process lacks Accessibility permission.
    pub fn snapshot(&mut self) -> Result<Snapshot, WindowError> {
        require_accessibility()?;
        autoreleasepool(|_| self.scan(false))
    }

    /// Request Accessibility access once. Until approved, return read-only
    /// Quartz metadata instead of guessing which windows accept AX actions.
    ///
    /// # Errors
    /// Returns an error if no graphical desktop is available or access is revoked during the scan.
    pub fn inspection_snapshot() -> Result<Snapshot, WindowError> {
        autoreleasepool(|_| {
            let quartz_only = !accessibility::request_accessibility();
            Self::default().scan(quartz_only)
        })
    }

    /// The application behind `process`, a PID and its count of normal windows,
    /// from the last scan if possible.
    fn owner(&self, process: (i32, usize)) -> Option<Owner> {
        if self.ignored.contains(&process) {
            return None;
        }
        let known = self.owners.iter().find(|owner| owner.info.pid == process.0);
        known.cloned().or_else(|| Owner::read(process.0))
    }

    fn scan(&mut self, quartz_only: bool) -> Result<Snapshot, WindowError> {
        static NEXT_ID: AtomicU64 = AtomicU64::new(1);
        let records = quartz_windows(false).ok_or(WindowError::NoDesktop)?;
        let pids = window_owners(&records);
        let frontmost = NSWorkspace::sharedWorkspace()
            .frontmostApplication()
            .map(|app| app.processIdentifier());
        let mut result = Snapshot {
            quartz_only,
            ..Snapshot::default()
        };
        let mut tracked = Vec::with_capacity(self.tracked.len());
        let mut owners = Vec::with_capacity(self.owners.len());
        let mut ignored = Vec::with_capacity(self.ignored.len());
        for group in pids.chunk_by(|a, b| a == b) {
            let process = (group[0], group.len());
            let pid = process.0;
            let Some(mut owner) = self.owner(process) else {
                ignored.push(process);
                continue;
            };
            owner.info.active = frontmost == Some(pid);
            let windows = if quartz_only {
                Vec::new()
            } else {
                match accessibility::windows(&owner.element) {
                    Ok(listed) => {
                        owner.info.hidden = listed.hidden.unwrap_or(owner.info.hidden);
                        let focused = listed.focused;
                        listed
                            .windows
                            .into_iter()
                            .map(|w| (focused.as_ref() == Some(&w), w))
                            .collect()
                    }
                    Err(AXError::APIDisabled) => return Err(WindowError::AccessibilityDenied),
                    Err(_) => {
                        // An unresponsive app is not evidence that its windows closed.
                        for old in self.tracked.iter().filter(|old| old.pid == pid) {
                            result.unavailable.push(old.id);
                            tracked.push(old.clone());
                        }
                        Vec::new()
                    }
                }
            };
            for (app_focused, element) in windows {
                let known = self
                    .tracked
                    .iter()
                    .find(|old| old.pid == pid && old.element == element);
                let id = known.map_or_else(
                    || WindowId(NEXT_ID.fetch_add(1, Ordering::Relaxed)),
                    |old| old.id,
                );
                let app_focused = Some(app_focused);
                let focused = if owner.info.active {
                    app_focused
                } else {
                    Some(false)
                };
                let earlier = known.and_then(|old| old.window.as_ref());
                let window = match observe(earlier, &element, id, pid, focused, app_focused) {
                    Ok(window) => {
                        result.windows.push(window.clone());
                        Some(window)
                    }
                    Err(AXError::InvalidUIElement) => continue,
                    Err(AXError::APIDisabled) => return Err(WindowError::AccessibilityDenied),
                    Err(_) => {
                        result.unavailable.push(id);
                        known.and_then(|old| old.window.clone())
                    }
                };
                tracked.push(Tracked {
                    id,
                    pid,
                    app: owner.app.clone(),
                    owner: owner.element.clone(),
                    element,
                    window,
                });
            }
            result.applications.push(owner.info.clone());
            owners.push(owner);
        }
        self.owners = owners;
        self.ignored = ignored;
        if quartz_only {
            result.windows = records
                .into_iter()
                .filter(|record| record.pid > 0 && record.pid.cast_unsigned() != std::process::id())
                .map(|record| {
                    record.into_observation(WindowId(NEXT_ID.fetch_add(1, Ordering::Relaxed)))
                })
                .collect();
            return Ok(result);
        }
        result.attach_quartz(records);
        self.tracked = tracked;
        Ok(result)
    }

    fn tracked_window(&self, id: WindowId) -> Result<&Tracked, WindowError> {
        self.tracked
            .iter()
            .find(|w| w.id == id)
            .ok_or(WindowError::UnknownWindow(id))
    }

    fn live_window(&self, id: WindowId) -> Result<&Tracked, WindowError> {
        let window = self.tracked_window(id)?;
        if window.app.isTerminated() {
            return Err(WindowError::UnknownWindow(id));
        }
        require_accessibility()?;
        Ok(window)
    }

    /// Inspect the attributes and actions advertised by a specific window.
    ///
    /// # Errors
    /// Returns an error if the window disappeared or the app did not respond.
    pub fn interface(&self, id: WindowId) -> Result<WindowInterface, WindowError> {
        Ok(accessibility::interface(&self.tracked_window(id)?.element)?)
    }

    /// Request an operation on the retained AX element, never a guessed Quartz match.
    ///
    /// # Errors
    /// Returns an error for stale IDs, invalid geometry or rejected operations.
    pub fn perform(&self, id: WindowId, action: WindowAction) -> Result<(), WindowError> {
        Ok(accessibility::perform(
            &self.tracked_window(id)?.element,
            action,
        )?)
    }

    /// Minimize a tracked window without activating its owner.
    /// If the app reports the minimized state, wait up to six seconds for confirmation.
    /// For apps that expose only a button, success means the app accepted the press.
    ///
    /// # Errors
    /// Returns an error for stale IDs, denied access, rejected requests or a timeout.
    pub fn minimize_window(&self, id: WindowId) -> Result<(), WindowError> {
        autoreleasepool(|_| self.live_window(id)?.set_minimized(true))
    }

    /// Minimize (`true`) or restore (`false`) several tracked windows without activating them.
    /// All requests start before the first confirmation, so the animations overlap.
    /// The results keep the order of `changes`.
    pub fn set_minimized(&self, changes: &[(WindowId, bool)]) -> Vec<Result<(), WindowError>> {
        autoreleasepool(|_| {
            let mut results: Vec<Result<(), WindowError>> = Vec::with_capacity(changes.len());
            let mut requests = Vec::with_capacity(changes.len());
            for (index, &(id, target)) in changes.iter().enumerate() {
                match self.live_window(id) {
                    Ok(window) => {
                        requests.push((window, target, window.request_minimized(target)));
                        results.push(Ok(()));
                    }
                    Err(error) => results.push(Err(error)),
                }
                debug_assert_eq!(results.len(), index + 1);
            }
            confirm_all(&mut requests);
            let mut confirmed = requests.into_iter();
            for result in results.iter_mut().filter(|result| result.is_ok()) {
                if let Some((_, _, Err(error))) = confirmed.next() {
                    *result = Err(error);
                }
            }
            results
        })
    }

    /// Restore a minimized window and fill its display's usable area without entering full screen.
    /// The display with the largest overlap wins. Offscreen windows use the primary display.
    /// Apps can constrain the requested size, for example to whole rows of text.
    /// Call on the main thread or while the main event loop runs.
    ///
    /// # Errors
    /// Returns an error if the window or display is unavailable or the app rejects a change.
    /// A failed resize does not undo a restore or move.
    pub fn maximize_window(&self, id: WindowId) -> Result<(), WindowError> {
        autoreleasepool(|_| {
            let window = self.live_window(id)?;
            window.set_minimized(false)?;
            let frame = accessibility::window_frame(&window.element)?
                .ok_or(WindowError::NoWindowFrame(id))?;
            let target = crate::screen::usable_frame(frame)?;
            Ok(accessibility::maximize(&window.element, frame, target)?)
        })
    }

    /// The usable area, without the menu bar and Dock, of the display that holds most of `frame`.
    /// Offscreen frames use the primary display.
    /// Call on the main thread or while the main event loop runs.
    ///
    /// # Errors
    /// Returns an error if no display is available or the main thread does not answer.
    pub fn usable_frame(frame: crate::Rect) -> Result<crate::Rect, WindowError> {
        crate::screen::usable_frame(frame)
    }

    /// Restore the tracked window if minimized, activate its owner and request keyboard focus.
    /// Use an ID from this desktop's snapshot. Run outside the event tap callback.
    ///
    /// By default, a focus change briefly outlines the window in the system accent color.
    /// Pass [`FocusPulse::Off`] to skip it. The outline needs a running main event loop
    /// and a readable window frame. It never delays the return until the animation ends.
    ///
    /// Accessibility must report this exact window as the active app's focused window.
    /// Polling starts immediately and repeats every 10 ms for up to 250 ms.
    /// Individual Accessibility calls can take longer.
    ///
    /// # Errors
    /// Returns an error for stale IDs, denied access, failed requests or unconfirmed focus.
    /// Failure does not undo changes to the window or its owner.
    pub fn focus_window(&self, id: WindowId, pulse: FocusPulse) -> Result<(), WindowError> {
        autoreleasepool(|_| {
            let Tracked {
                app,
                owner,
                element,
                ..
            } = self.live_window(id)?;
            let highlight = pulse::should_show(pulse, || {
                accessibility::has_global_focus(owner, element, || app.isActive())
                    .ok()
                    .flatten()
            });
            accessibility::restore_if_minimized(element)?;
            if app.isHidden() && !app.unhide() {
                return Err(WindowError::ActivationRejected(id));
            }
            if !app.isActive() && !app.activateWithOptions(NSApplicationActivationOptions::empty())
            {
                return Err(WindowError::ActivationRejected(id));
            }
            accessibility::focus(element)?;

            // AppKit can cache isActive until the next run loop turn.
            confirm(
                Duration::from_millis(250),
                WindowError::FocusNotConfirmed(id),
                || {
                    Ok(
                        accessibility::has_global_focus(owner, element, || app.isActive())?
                            == Some(true),
                    )
                },
            )?;
            pulse::show(if highlight {
                accessibility::window_frame(element).ok().flatten()
            } else {
                None
            });
            Ok(())
        })
    }
}

impl Application {
    /// Obtain the owner's icon on demand rather than decoding icons on every scan.
    pub fn icon_tiff(&self) -> Option<Vec<u8>> {
        let app = NSRunningApplication::runningApplicationWithProcessIdentifier(self.pid)?;
        if app.launchDate().map(|d| d.timeIntervalSince1970()) != self.launched_at_unix_seconds {
            return None;
        }
        Some(app.icon()?.TIFFRepresentation()?.to_vec())
    }
}
