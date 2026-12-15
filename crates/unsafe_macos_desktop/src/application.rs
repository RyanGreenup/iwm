use std::sync::atomic::{AtomicU64, Ordering};

use objc2::rc::{Retained, autoreleasepool};
use objc2_app_kit::{NSApplicationActivationPolicy, NSRunningApplication, NSWorkspace};
use objc2_application_services::{AXError, AXIsProcessTrusted, AXUIElement};
use objc2_core_foundation::CFRetained;
use thiserror::Error;

use crate::{
    Application, Rect, Snapshot, WindowId, WindowInterface, accessibility, quartz_windows,
};

#[derive(Debug, Error)]
pub enum WindowError {
    #[error("enable Accessibility access for this app in System Settings")]
    AccessibilityDenied,
    #[error("window {0:?} is no longer tracked")]
    UnknownWindow(WindowId),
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

impl Desktop {
    /// Read other applications' windows. Run outside the event tap callback.
    ///
    /// # Errors
    /// Returns an error if this process lacks Accessibility permission.
    pub fn snapshot(&mut self) -> Result<Snapshot, WindowError> {
        // SAFETY: This query takes no arguments and never requests permission.
        if !unsafe { AXIsProcessTrusted() } {
            return Err(WindowError::AccessibilityDenied);
        }
        autoreleasepool(|_| self.scan())
    }

    fn scan(&mut self) -> Result<Snapshot, WindowError> {
        static NEXT_ID: AtomicU64 = AtomicU64::new(1);
        let mut result = Snapshot::default();
        let mut tracked = Vec::with_capacity(self.tracked.len());
        for app in NSWorkspace::sharedWorkspace().runningApplications() {
            let pid = app.processIdentifier();
            if pid <= 0
                || pid.cast_unsigned() == std::process::id()
                || app.isTerminated()
                || app.activationPolicy() == NSApplicationActivationPolicy::Prohibited
            {
                continue;
            }
            let active = app.isActive();
            result.applications.push(Application {
                pid,
                active,
                hidden: app.isHidden(),
                name: app.localizedName().map(|s| s.to_string()),
                bundle_id: app.bundleIdentifier().map(|s| s.to_string()),
                bundle_path: app.bundleURL().and_then(|s| s.to_file_path()),
                executable_path: app.executableURL().and_then(|s| s.to_file_path()),
                launched_at_unix_seconds: app.launchDate().map(|d| d.timeIntervalSince1970()),
                architecture: app.executableArchitecture(),
                activation_policy: app.activationPolicy().0,
                finished_launching: app.isFinishedLaunching(),
                owns_menu_bar: app.ownsMenuBar(),
            });
            let (windows, focus) = match accessibility::windows(pid) {
                Ok(pair) => pair,
                Err(AXError::APIDisabled) => return Err(WindowError::AccessibilityDenied),
                Err(_) => {
                    // An unresponsive app is not evidence that its windows closed.
                    for old in self.tracked.iter().filter(|old| old.app == app) {
                        result.unavailable.push(old.id);
                        tracked.push(Tracked {
                            id: old.id,
                            app: app.clone(),
                            element: old.element.clone(),
                        });
                    }
                    continue;
                }
            };
            for element in windows {
                let id = self
                    .tracked
                    .iter()
                    .find(|old| old.app == app && old.element == element)
                    .map_or_else(
                        || WindowId(NEXT_ID.fetch_add(1, Ordering::Relaxed)),
                        |old| old.id,
                    );
                let focused = if active {
                    focus.as_ref().map(|key| key == &element)
                } else {
                    Some(false)
                };
                match accessibility::window(&element, id, pid, focused) {
                    Ok(window) => result.windows.push(window),
                    Err(AXError::InvalidUIElement) => continue,
                    Err(AXError::APIDisabled) => return Err(WindowError::AccessibilityDenied),
                    Err(_) => result.unavailable.push(id),
                }
                tracked.push(Tracked {
                    id,
                    app: app.clone(),
                    element,
                });
            }
        }
        if let Some(records) = quartz_windows(false) {
            result.attach_quartz(records);
        }
        self.tracked = tracked;
        Ok(result)
    }

    fn element(&self, id: WindowId) -> Result<&AXUIElement, WindowError> {
        self.tracked
            .iter()
            .find(|w| w.id == id)
            .map(|w| &*w.element)
            .ok_or(WindowError::UnknownWindow(id))
    }

    /// Read the current frame only if the tracked window still has focus.
    /// This avoids a desktop scan on each key repeat.
    ///
    /// # Errors
    /// Returns an error if Accessibility cannot query the frontmost app.
    pub fn focused_frame(&self, id: WindowId) -> Result<Option<Rect>, WindowError> {
        let Some(window) = self.tracked.iter().find(|w| w.id == id) else {
            return Ok(None);
        };
        autoreleasepool(|_| {
            let Some(app) = NSWorkspace::sharedWorkspace().frontmostApplication() else {
                return Ok(None);
            };
            if app != window.app {
                return Ok(None);
            }
            Ok(accessibility::focused_frame(
                app.processIdentifier(),
                &window.element,
            )?)
        })
    }

    /// Inspect the attributes and actions advertised by a specific window.
    ///
    /// # Errors
    /// Returns an error if the window disappeared or the app did not respond.
    pub fn interface(&self, id: WindowId) -> Result<WindowInterface, WindowError> {
        Ok(accessibility::interface(self.element(id)?)?)
    }

    /// Request an operation on the retained AX element, never a guessed Quartz match.
    ///
    /// # Errors
    /// Returns an error for stale IDs, invalid geometry or rejected operations.
    pub fn perform(&self, id: WindowId, action: WindowAction) -> Result<(), WindowError> {
        Ok(accessibility::perform(self.element(id)?, action)?)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WindowAction {
    Move { x: f64, y: f64 },
    Resize { width: f64, height: f64 },
    Minimize(bool),
    Raise,
    Close,
    Zoom,
    ToggleFullscreen,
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
