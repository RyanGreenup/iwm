use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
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
    Application, FocusPulse, Snapshot, WindowAction, WindowId, WindowInterface, accessibility,
    pulse, quartz_windows,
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

struct Tracked {
    id: WindowId,
    app: Retained<NSRunningApplication>,
    owner: CFRetained<AXUIElement>,
    element: CFRetained<AXUIElement>,
}

/// Keep one instance across snapshots. AX identity survives moves and title changes.
#[derive(Default)]
pub struct Desktop {
    tracked: Vec<Tracked>,
}

impl std::fmt::Debug for Desktop {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Desktop")
            .field("windows", &self.tracked.len())
            .finish()
    }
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

    fn scan(&mut self, quartz_only: bool) -> Result<Snapshot, WindowError> {
        static NEXT_ID: AtomicU64 = AtomicU64::new(1);
        let mut result = Snapshot {
            quartz_only,
            ..Snapshot::default()
        };
        let mut tracked = Vec::with_capacity(self.tracked.len());
        for_each_application(|app, info| {
            let pid = info.pid;
            let active = info.active;
            result.applications.push(info);
            if quartz_only {
                return Ok(());
            }
            let owner = accessibility::application(pid);
            let (windows, focus) = match accessibility::windows(&owner) {
                Ok(pair) => pair,
                Err(AXError::APIDisabled) => return Err(WindowError::AccessibilityDenied),
                Err(_) => {
                    // An unresponsive app is not evidence that its windows closed.
                    for old in self.tracked.iter().filter(|old| &old.app == app) {
                        result.unavailable.push(old.id);
                        tracked.push(Tracked {
                            id: old.id,
                            app: app.clone(),
                            owner: old.owner.clone(),
                            element: old.element.clone(),
                        });
                    }
                    return Ok(());
                }
            };
            for element in windows {
                let id = self
                    .tracked
                    .iter()
                    .find(|old| &old.app == app && old.element == element)
                    .map_or_else(
                        || WindowId(NEXT_ID.fetch_add(1, Ordering::Relaxed)),
                        |old| old.id,
                    );
                let app_focused = focus.as_ref().map(|key| key == &element);
                let focused = if active { app_focused } else { Some(false) };
                match accessibility::window(&element, id, pid, focused, app_focused) {
                    Ok(window) => result.windows.push(window),
                    Err(AXError::InvalidUIElement) => continue,
                    Err(AXError::APIDisabled) => return Err(WindowError::AccessibilityDenied),
                    Err(_) => result.unavailable.push(id),
                }
                tracked.push(Tracked {
                    id,
                    app: app.clone(),
                    owner: owner.clone(),
                    element,
                });
            }
            Ok(())
        })?;
        if quartz_only {
            let records = quartz_windows(false).ok_or(WindowError::NoDesktop)?;
            result.windows = records
                .into_iter()
                .filter(|record| record.pid > 0 && record.pid.cast_unsigned() != std::process::id())
                .map(|record| {
                    record.into_observation(WindowId(NEXT_ID.fetch_add(1, Ordering::Relaxed)))
                })
                .collect();
            return Ok(result);
        }
        if let Some(records) = quartz_windows(false) {
            result.attach_quartz(records);
        }
        self.tracked = tracked;
        Ok(result)
    }

    fn tracked_window(&self, id: WindowId) -> Result<&Tracked, WindowError> {
        self.tracked
            .iter()
            .find(|w| w.id == id)
            .ok_or(WindowError::UnknownWindow(id))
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
            } = self.tracked_window(id)?;
            if app.isTerminated() {
                return Err(WindowError::UnknownWindow(id));
            }
            require_accessibility()?;
            let highlight = pulse::should_show(pulse, || {
                accessibility::has_global_focus(owner, element)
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
            let deadline = Instant::now() + Duration::from_millis(250);
            while accessibility::has_global_focus(owner, element)? != Some(true) {
                let remaining = deadline.saturating_duration_since(Instant::now());
                std::thread::sleep(remaining.min(Duration::from_millis(10)));
                if Instant::now() >= deadline {
                    return Err(WindowError::FocusNotConfirmed(id));
                }
            }
            pulse::show(if highlight {
                accessibility::window_frame(element)
            } else {
                None
            });
            Ok(())
        })
    }
}

// Stream thread-safe AppKit reads to the AX thread in NSWorkspace order.
// Each worker sends one result per slot, including skipped applications.
fn for_each_application(
    mut visit: impl FnMut(&Retained<NSRunningApplication>, Application) -> Result<(), WindowError>,
) -> Result<(), WindowError> {
    const WORKERS: usize = 4;
    let apps = NSWorkspace::sharedWorkspace()
        .runningApplications()
        .to_vec();
    std::thread::scope(|scope| {
        let mut streams = Vec::with_capacity(WORKERS);
        for offset in 0..WORKERS.min(apps.len()) {
            let batch = apps.iter().skip(offset).step_by(WORKERS);
            let (tx, rx) = mpsc::sync_channel(4);
            streams.push(rx);
            scope.spawn(move || {
                autoreleasepool(|_| {
                    for app in batch {
                        let item = Application::read(app).map(|info| (app, info));
                        if tx.send(item).is_err() {
                            break;
                        }
                    }
                });
            });
        }
        for rx in streams.iter().cycle().take(apps.len()) {
            if let Some((app, info)) = rx.recv().expect("application reader exited early") {
                visit(app, info)?;
            }
        }
        Ok(())
    })
}

impl Application {
    fn read(app: &NSRunningApplication) -> Option<Self> {
        let policy = app.activationPolicy();
        if policy == NSApplicationActivationPolicy::Prohibited || app.isTerminated() {
            return None;
        }
        let pid = app.processIdentifier();
        if pid <= 0 || pid.cast_unsigned() == std::process::id() {
            return None;
        }
        Some(Self {
            pid,
            active: app.isActive(),
            hidden: app.isHidden(),
            name: app.localizedName().map(|s| s.to_string()),
            bundle_id: app.bundleIdentifier().map(|s| s.to_string()),
            bundle_path: app.bundleURL().and_then(|s| s.to_file_path()),
            executable_path: app.executableURL().and_then(|s| s.to_file_path()),
            launched_at_unix_seconds: app.launchDate().map(|d| d.timeIntervalSince1970()),
            architecture: app.executableArchitecture(),
            activation_policy: policy.0,
            finished_launching: app.isFinishedLaunching(),
            owns_menu_bar: app.ownsMenuBar(),
        })
    }

    /// Obtain the owner's icon on demand rather than decoding icons on every scan.
    pub fn icon_tiff(&self) -> Option<Vec<u8>> {
        let app = NSRunningApplication::runningApplicationWithProcessIdentifier(self.pid)?;
        if app.launchDate().map(|d| d.timeIntervalSince1970()) != self.launched_at_unix_seconds {
            return None;
        }
        Some(app.icon()?.TIFFRepresentation()?.to_vec())
    }
}
