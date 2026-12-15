//! Owned snapshots. No native handles cross the desktop boundary.

use std::fmt;
use std::path::PathBuf;

/// Local identity for the lifetime of an observed Accessibility window, not a Quartz ID.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq, serde::Serialize)]
pub struct WindowId(pub u64);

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

#[derive(Debug, PartialEq, serde::Serialize)]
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
#[derive(Debug, PartialEq, serde::Serialize)]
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

#[derive(Debug, Default, PartialEq, serde::Serialize)]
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
    pub main: Option<bool>,
    pub focused: Option<bool>,
    pub minimized: Option<bool>,
    pub modal: Option<bool>,
    pub enabled: Option<bool>,
    pub busy: Option<bool>,
    pub capabilities: WindowCapabilities,
    /// Absent if Quartz cannot distinguish this window from another one.
    pub quartz: Option<QuartzWindow>,
}

#[derive(Debug, Default, serde::Serialize)]
pub struct Snapshot {
    pub applications: Vec<Application>,
    pub windows: Vec<Window>,
    /// Previously seen windows that could not be read, not confirmed closures.
    pub unavailable: Vec<WindowId>,
}

impl fmt::Display for Snapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Applications ({})", self.applications.len())?;
        for app in &self.applications {
            let name = app
                .name
                .as_deref()
                .or(app.bundle_id.as_deref())
                .unwrap_or("<unknown>");
            write!(f, "\n  pid={} {name:?}", app.pid)?;
            if app.active {
                f.write_str(" active")?;
            }
            if app.hidden {
                f.write_str(" hidden")?;
            }
        }
        write!(f, "\nWindows ({})", self.windows.len())?;
        for window in &self.windows {
            write!(f, "\n  id={} pid={}", window.id.0, window.pid)?;
            if let Some(title) = &window.title {
                write!(f, " {title:?}")?;
            }
            if let Some(Rect {
                x,
                y,
                width,
                height,
            }) = window.frame
            {
                write!(f, " {width}x{height} at ({x}, {y})")?;
            }
            if window.focused == Some(true) {
                f.write_str(" focused")?;
            }
            if window.minimized == Some(true) {
                f.write_str(" minimized")?;
            }
        }
        for id in &self.unavailable {
            write!(f, "\n  unavailable: {}", id.0)?;
        }
        Ok(())
    }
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
