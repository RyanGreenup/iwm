//! Owned snapshots. No native handles cross the desktop boundary.

use std::fmt;
use std::path::PathBuf;

/// Local identity for the lifetime of an observed Accessibility window, not a Quartz ID.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq, serde::Serialize)]
pub struct WindowId(pub u64);

/// Independent kinds of focus. A window can have more than one at once.
/// Neither stacking order nor pointer location establishes focus.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FocusKind {
    /// The active app's `AXFocusedWindow`, which receives keyboard input.
    Global,
    /// The owner's `AXFocusedWindow`. An app can keep this selection in the background.
    Application,
    /// The owner's principal window (`AXMain`). A document can remain main
    /// while a panel has keyboard focus.
    Main,
}

/// Visual feedback for one focus request.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum FocusPulse {
    /// Briefly outline the newly focused window unless Reduce Motion is on.
    #[default]
    On,
    /// Change focus without an outline.
    Off,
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

/// Global points, measured from the top left of the primary display.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    pub fn contains(&self, x: f64, y: f64) -> bool {
        self.x <= x && x < self.x + self.width && self.y <= y && y < self.y + self.height
    }
}

bitflags::bitflags! {
    /// Operations advertised by the window at observation time.
    #[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
    pub struct WindowCapabilities: u8 {
        const MOVE = 1;
        const RESIZE = 1 << 1;
        const MINIMIZE = 1 << 2;
        const CLOSE = 1 << 3;
        const ZOOM = 1 << 4;
        const FULLSCREEN = 1 << 5;
        const RAISE = 1 << 6;
    }
}

impl fmt::Display for WindowCapabilities {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_empty() {
            f.write_str("NONE")
        } else {
            bitflags::parser::to_writer(self, f)
        }
    }
}

impl serde::Serialize for WindowCapabilities {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

/// An application that owns a normal window.
///
/// Each snapshot reads `active` and `hidden`. A `Desktop` that takes several
/// snapshots reads the other fields when it first sees the application.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "Independent AppKit flags, not a state machine"
)]
pub struct Application {
    pub pid: i32,
    pub name: Option<String>,
    pub bundle_id: Option<String>,
    pub bundle_path: Option<PathBuf>,
    pub executable_path: Option<PathBuf>,
    pub launched_at_unix_seconds: Option<f64>,
    pub architecture: isize,
    pub activation_policy: isize,
    pub active: bool,
    pub hidden: bool,
    pub finished_launching: bool,
    pub owns_menu_bar: bool,
}

/// Supplementary `WindowServer` data. Never use it to address an AX operation.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct QuartzWindow {
    pub id: u32,
    pub pid: i32,
    pub title: Option<String>,
    pub frame: Rect,
    pub layer: i32,
    pub on_screen: bool,
    pub alpha: Option<f64>,
    pub memory_bytes: Option<i64>,
    pub store_type: Option<i32>,
    pub sharing_state: Option<i32>,
    pub in_video_memory: bool,
}

#[cfg(any(target_os = "macos", test))]
impl QuartzWindow {
    pub(crate) fn into_observation(self, id: WindowId) -> Window {
        Window {
            id,
            pid: self.pid,
            title: self.title.clone(),
            frame: Some(self.frame),
            quartz: Some(self),
            ..Window::default()
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct Window {
    pub id: WindowId,
    pub pid: i32,
    pub title: Option<String>,
    pub identifier: Option<String>,
    pub role: Option<String>,
    pub subrole: Option<String>,
    pub role_description: Option<String>,
    pub description: Option<String>,
    pub help: Option<String>,
    pub document: Option<String>,
    pub filename: Option<String>,
    pub edited: Option<bool>,
    pub frame: Option<Rect>,
    /// Whether the owner marked this as its principal window (`AXMain`).
    pub main: Option<bool>,
    /// Whether this was the active app's `AXFocusedWindow`.
    pub focused: Option<bool>,
    /// Whether this was the owner's `AXFocusedWindow`, even in the background.
    pub app_focused: Option<bool>,
    pub minimized: Option<bool>,
    pub modal: Option<bool>,
    pub enabled: Option<bool>,
    pub busy: Option<bool>,
    pub capabilities: WindowCapabilities,
    /// Absent if Quartz cannot distinguish this window from another one.
    pub quartz: Option<QuartzWindow>,
}

impl Window {
    /// Return the focus state at snapshot time, not a live reading.
    /// `None` means unknown. `Some(false)` means the window lacked this kind of focus.
    pub fn is_focused(&self, kind: FocusKind) -> Option<bool> {
        match kind {
            FocusKind::Global => self.focused,
            FocusKind::Application => self.app_focused,
            FocusKind::Main => self.main,
        }
    }
}

// A different frontmost app rules out global focus even if it has no windows.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn global_focus<E>(
    owner_active: bool,
    read_window: impl FnOnce() -> Result<Option<bool>, E>,
) -> Result<Option<bool>, E> {
    if owner_active {
        read_window()
    } else {
        Ok(Some(false))
    }
}

#[derive(Debug, Default, serde::Serialize)]
pub struct Snapshot {
    /// True when the system has not granted Accessibility access. AX fields are unknown.
    pub quartz_only: bool,
    pub applications: Vec<Application>,
    pub windows: Vec<Window>,
    /// Previously seen windows that could not be read, not confirmed closures.
    pub unavailable: Vec<WindowId>,
}

#[cfg(any(target_os = "macos", test))]
impl Snapshot {
    pub(crate) fn attach_quartz(&mut self, records: Vec<QuartzWindow>) {
        // Require a unique match in both directions. Titles can be redacted.
        let mut counts = vec![0_usize; self.windows.len()];
        for record in records {
            let mut candidate = None;
            let mut matches = 0;
            for (window, count) in self.windows.iter_mut().zip(&mut counts) {
                if window.pid != record.pid
                    || window.frame != Some(record.frame)
                    || matches!((&window.title, &record.title), (Some(a), Some(b)) if a != b)
                {
                    continue;
                }
                *count += 1;
                matches += 1;
                window.quartz = None;
                if *count == 1 {
                    candidate = Some(window);
                }
            }
            if matches == 1
                && let Some(window) = candidate
            {
                window.quartz = Some(record);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(id: u64) -> Window {
        Window {
            id: WindowId(id),
            pid: 42,
            frame: Some(Rect::default()),
            ..Window::default()
        }
    }

    fn record(id: u32) -> QuartzWindow {
        QuartzWindow {
            id,
            pid: 42,
            title: None,
            frame: Rect::default(),
            layer: 0,
            on_screen: true,
            alpha: None,
            memory_bytes: None,
            store_type: None,
            sharing_state: None,
            in_video_memory: false,
        }
    }

    #[test]
    fn a_windowless_frontmost_app_rules_out_focus_in_other_apps() {
        let no_window = || Ok::<_, ()>(None);
        assert_eq!(global_focus(false, no_window), Ok(Some(false)));
        assert_eq!(global_focus(true, no_window), Ok(None));
        assert_eq!(
            global_focus(true, || Err("unavailable")),
            Err("unavailable")
        );
    }

    #[test]
    fn quartz_only_observations_do_not_infer_focus_or_minimization() {
        let mut raw = record(77);
        raw.on_screen = false;
        raw.frame.x = -42.0;
        let window = raw.into_observation(WindowId(3));
        assert_eq!(window.id, WindowId(3));
        assert_eq!(window.quartz.as_ref().unwrap().id, 77);
        assert_eq!(
            window.frame,
            Some(Rect {
                x: -42.0,
                ..Rect::default()
            })
        );
        assert_eq!(window.title, None);
        for kind in [FocusKind::Global, FocusKind::Application, FocusKind::Main] {
            assert_eq!(window.is_focused(kind), None);
        }
        assert_eq!(window.minimized, None);
        assert!(window.capabilities.is_empty());
    }

    #[test]
    fn ambiguous_records_are_never_assigned_to_a_window() {
        let mut snapshot = Snapshot {
            windows: vec![window(1)],
            ..Snapshot::default()
        };
        snapshot.attach_quartz(vec![record(10), record(11)]);
        assert!(snapshot.windows[0].quartz.is_none());
        snapshot.windows.push(window(2));
        snapshot.attach_quartz(vec![record(12)]);
        assert!(snapshot.windows.iter().all(|w| w.quartz.is_none()));
    }

    #[test]
    fn matches_require_the_owner_and_frame_and_respect_available_titles() {
        let mut snapshot = Snapshot {
            windows: vec![window(1), window(2)],
            ..Snapshot::default()
        };
        snapshot.windows[0].title = Some("a".into());
        snapshot.windows[1].title = Some("b".into());
        let mut other = record(10);
        other.pid = 23;
        let mut moved = record(11);
        moved.frame.x = 7.0;
        let mut matching = record(12);
        matching.title = Some("b".into());
        snapshot.attach_quartz(vec![other, moved, matching]);
        assert!(snapshot.windows[0].quartz.is_none());
        assert_eq!(snapshot.windows[1].quartz.as_ref().unwrap().id, 12);
    }

    #[test]
    fn adjacent_frames_do_not_both_contain_the_cursor() {
        let left = Rect {
            x: -100.0,
            y: -50.0,
            width: 100.0,
            height: 100.0,
        };
        assert!(left.contains(-100.0, -50.0));
        assert!(!left.contains(0.0, 0.0));
        assert!(!left.contains(-10.0, 50.0));
    }
}
