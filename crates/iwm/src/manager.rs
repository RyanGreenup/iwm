//! Replace desktop observations on each command. Keep iwm preferences by window ID.

use std::collections::HashMap;
use std::time::{Duration, Instant};

#[cfg(any(target_os = "macos", test))]
use macos_desktop::WindowAction;
use macos_desktop::{Application, Snapshot, WindowId};
#[cfg(target_os = "macos")]
use macos_desktop::{Desktop, FocusPulse, WindowError};

use crate::animation::{Animation, Easing};
#[cfg(any(target_os = "macos", test))]
use crate::hotkeys::Command;
use crate::{FocusKind, Window, WindowState};

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct WorkspaceId(pub String);

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Layout {
    #[default]
    Fibonacci,
}

#[derive(Debug)]
pub struct Workspace {
    pub id: WorkspaceId,
    pub layout: Layout,
    pub master_ratio: f64,
}

#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Copy, Debug)]
enum Change {
    Resize { from: f64, to: f64, height: f64 },
    Move { from: (f64, f64), to: (f64, f64) },
}

#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Copy, Debug)]
struct Transition {
    id: WindowId,
    change: Change,
    animation: Option<Animation>,
}

#[cfg(any(target_os = "macos", test))]
impl Transition {
    const FINE_STEP: f64 = 20.0;

    fn large_step(dimension: f64) -> f64 {
        (dimension * 0.25).max(2.0 * Self::FINE_STEP)
    }

    fn move_to(
        window: &macos_desktop::Window,
        x: f64,
        y: f64,
        animation: Animation,
    ) -> Option<Self> {
        let frame = window.frame?;
        Some(Self {
            id: window.id,
            change: Change::Move {
                from: (frame.x, frame.y),
                to: (x, y),
            },
            animation: Some(animation),
        })
    }

    fn frame(self, progress: f64) -> (WindowId, WindowAction) {
        let interpolate = |from: f64, to: f64| {
            if progress >= 1.0 {
                to
            } else {
                from + (to - from) * progress
            }
        };
        let action = match self.change {
            Change::Resize { from, to, height } => WindowAction::Resize {
                width: interpolate(from, to),
                height,
            },
            Change::Move { from, to } => WindowAction::Move {
                x: interpolate(from.0, to.0),
                y: interpolate(from.1, to.1),
            },
        };
        (self.id, action)
    }

    fn apply<E>(
        self,
        mut perform: impl FnMut(WindowId, WindowAction) -> Result<(), E>,
    ) -> Result<(), E> {
        let unchanged = match self.change {
            Change::Resize { from, to, .. } => (to - from).abs() < f64::EPSILON,
            Change::Move { from, to } => from == to,
        };
        if unchanged {
            return Ok(());
        }
        let mut render = |progress| {
            let (id, action) = self.frame(progress);
            perform(id, action)
        };
        let Some(animation) = self.animation else {
            return render(1.0);
        };
        animation.try_animate(|_, progress| {
            // The snapshot already describes the starting frame.
            if progress > 0.0 {
                render(progress)?;
            }
            Ok(())
        })
    }
}

#[derive(Debug)]
pub struct Manager {
    pub active_workspace: Workspace,
    /// Only large steps use this animation. Fine adjustments always apply immediately.
    pub resize_animation: Animation,
    pub move_animation: Animation,
    pub applications: HashMap<i32, Application>,
    /// Only windows that the most recent snapshot could read.
    pub windows: HashMap<WindowId, macos_desktop::Window>,
    pub window_state: HashMap<WindowId, WindowState>,
    focus_history: Vec<WindowId>,
    focused: Option<WindowId>,
    /// Print acquisition time to stderr, excluding manager updates and window actions.
    #[cfg(target_os = "macos")]
    pub log_snapshot_timing: bool,
    #[cfg(target_os = "macos")]
    desktop: Desktop,
}

impl Default for Manager {
    fn default() -> Self {
        Self::new(WorkspaceId("1".into()))
    }
}

impl Manager {
    pub fn new(workspace: WorkspaceId) -> Self {
        let animation = Animation {
            duration: Duration::from_millis(300),
            easing: Easing::EaseInOut,
        };
        Self {
            active_workspace: Workspace {
                id: workspace,
                layout: Layout::Fibonacci,
                master_ratio: 0.5,
            },
            resize_animation: animation,
            move_animation: animation,
            applications: HashMap::new(),
            windows: HashMap::new(),
            window_state: HashMap::new(),
            focus_history: Vec::new(),
            focused: None,
            #[cfg(target_os = "macos")]
            log_snapshot_timing: false,
            #[cfg(target_os = "macos")]
            desktop: Desktop::default(),
        }
    }

    pub fn window(&self, id: WindowId) -> Option<Window<'_>> {
        Some(Window {
            observed: self.windows.get(&id)?,
            state: self.window_state.get(&id)?,
        })
    }

    pub fn focused(&self) -> Option<Window<'_>> {
        self.window(self.focused?)
    }

    /// Most recently focused first. A window occurs at most once.
    pub fn focus_history(&self) -> &[WindowId] {
        &self.focus_history
    }

    /// Refresh observations without changing manager policy or losing state on AX errors.
    ///
    /// # Errors
    /// If Accessibility access is denied, the last snapshot stays intact.
    #[cfg(target_os = "macos")]
    pub fn refresh(&mut self) -> Result<(), WindowError> {
        let snapshot = capture_snapshot(self.log_snapshot_timing, || self.desktop.snapshot())?;
        self.update(snapshot);
        Ok(())
    }

    /// Focus a window from this manager's observations, then refresh the snapshot.
    /// IDs from a separate `Desktop::inspection_snapshot` do not belong to this manager.
    /// Use `FocusPulse::default()` to briefly outline the newly focused window,
    /// or [`FocusPulse::Off`] to skip the pulse. The main event loop runs the animation.
    /// Run outside the event tap callback. Focus confirmation can block for 250 ms
    /// or longer if Accessibility calls take more time.
    ///
    /// The new snapshot is a separate observation. It can lag behind confirmation
    /// or reflect a later focus change. Call [`Self::refresh`] again after a run loop turn
    /// if you need a newer observation.
    ///
    /// # Errors
    /// If activation, confirmation or refresh fails, the snapshot and history stay
    /// unchanged. The desktop can still change.
    #[cfg(target_os = "macos")]
    pub fn focus_window(&mut self, id: WindowId, pulse: FocusPulse) -> Result<(), WindowError> {
        self.desktop.focus_window(id, pulse)?;
        self.refresh()
    }

    /// Take a fresh snapshot for each command, including key repeats.
    ///
    /// # Errors
    /// Returns an error if the snapshot fails, focus has no frame, or macOS rejects the action.
    #[cfg(target_os = "macos")]
    pub fn execute(&mut self, command: Command) -> Result<(), WindowError> {
        self.refresh()?;
        let transition = self
            .action_for(command)
            .ok_or(WindowError::NoFocusedFrame)?;
        transition.apply(|id, action| self.desktop.perform(id, action))
    }

    /// Move the focused window's top-left corner to absolute screen coordinates in points.
    /// The origin is the primary display's top-left corner. Positive y points down.
    ///
    /// # Errors
    /// Returns an error if the snapshot fails, focus has no frame, or macOS rejects the move.
    #[cfg(target_os = "macos")]
    pub fn move_focused_to(&mut self, x: f64, y: f64) -> Result<(), WindowError> {
        self.refresh()?;
        let transition = self
            .focused()
            .and_then(|window| Transition::move_to(window.observed, x, y, self.move_animation))
            .ok_or(WindowError::NoFocusedFrame)?;
        transition.apply(|id, action| self.desktop.perform(id, action))
    }

    #[cfg(any(target_os = "macos", test))]
    fn action_for(&self, command: Command) -> Option<Transition> {
        use Command::{
            MoveDown, MoveLeft, MoveRight, MoveUp, ResizeLeft, ResizeLeftLarge, ResizeRight,
            ResizeRightLarge,
        };

        let window = self.focused()?.observed;
        let frame = window.frame?;
        let move_to = |x, y| Transition::move_to(window, x, y, self.move_animation);
        let resize = |points: f64, animation| {
            Some(Transition {
                id: window.id,
                change: Change::Resize {
                    from: frame.width,
                    to: (frame.width + points).max(1.0),
                    height: frame.height,
                },
                animation,
            })
        };
        match command {
            ResizeLeft => resize(-Transition::FINE_STEP, None),
            ResizeRight => resize(Transition::FINE_STEP, None),
            ResizeLeftLarge => resize(
                -Transition::large_step(frame.width),
                Some(self.resize_animation),
            ),
            ResizeRightLarge => resize(
                Transition::large_step(frame.width),
                Some(self.resize_animation),
            ),
            MoveLeft => move_to(frame.x - Transition::large_step(frame.width), frame.y),
            MoveDown => move_to(frame.x, frame.y + Transition::large_step(frame.height)),
            MoveUp => move_to(frame.x, frame.y - Transition::large_step(frame.height)),
            MoveRight => move_to(frame.x + Transition::large_step(frame.width), frame.y),
        }
    }

    /// Replace the entire snapshot. An unreadable window keeps its preferences, not its old frame.
    pub fn update(&mut self, snapshot: Snapshot) {
        let now = Instant::now();
        self.applications.clear();
        self.applications
            .extend(snapshot.applications.into_iter().map(|app| (app.pid, app)));
        let mut focused = None;
        for window in &snapshot.windows {
            let id = window.id;
            let state = self
                .window_state
                .entry(id)
                .or_insert_with(|| WindowState::new(self.active_workspace.id.clone(), now));
            if self.windows.get(&id) != Some(window) {
                state.updated_at = now;
            }
            if window.is_focused(FocusKind::Global) == Some(true) {
                focused = Some(id);
            }
        }
        self.windows.clear();
        self.windows.extend(
            snapshot
                .windows
                .into_iter()
                .map(|window| (window.id, window)),
        );
        self.window_state
            .retain(|id, _| self.windows.contains_key(id) || snapshot.unavailable.contains(id));
        self.focus_history
            .retain(|id| self.window_state.contains_key(id));
        if focused != self.focused
            && let Some(id) = focused
        {
            if let Some(state) = self.window_state.get_mut(&id) {
                state.last_focused = Some(now);
            }
            self.focus_history.retain(|previous| *previous != id);
            self.focus_history.insert(0, id);
        }
        self.focused = focused;
    }
}

/// Read the desktop once without installing hotkeys or changing any windows.
/// Without Accessibility access, ask for approval and return a Quartz-only snapshot.
///
/// # Errors
/// Returns an error if the desktop is unavailable or access changes during the scan.
#[cfg(target_os = "macos")]
pub fn snapshot(log_timing: bool) -> Result<Snapshot, WindowError> {
    capture_snapshot(log_timing, Desktop::inspection_snapshot)
}

#[cfg(target_os = "macos")]
fn capture_snapshot(
    log_timing: bool,
    capture: impl FnOnce() -> Result<Snapshot, WindowError>,
) -> Result<Snapshot, WindowError> {
    if log_timing {
        timed_snapshot(std::io::stderr(), capture)
    } else {
        capture()
    }
}

#[cfg(any(target_os = "macos", test))]
fn timed_snapshot<E>(
    mut output: impl std::io::Write,
    capture: impl FnOnce() -> Result<Snapshot, E>,
) -> Result<Snapshot, E> {
    let start = Instant::now();
    let result = capture();
    let ms = start.elapsed().as_secs_f64() * 1000.0;
    // A closed log stream must not interrupt hotkey handling.
    let _ = match &result {
        Ok(snapshot) => writeln!(
            output,
            "iwm snapshot duration_ms={ms:.3} apps={} windows={} unavailable={}",
            snapshot.applications.len(),
            snapshot.windows.len(),
            snapshot.unavailable.len(),
        ),
        Err(_) => writeln!(output, "iwm snapshot duration_ms={ms:.3} status=error"),
    };
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(id: u64, focused: bool) -> macos_desktop::Window {
        macos_desktop::Window {
            id: WindowId(id),
            focused: Some(focused),
            ..macos_desktop::Window::default()
        }
    }

    #[test]
    fn snapshot_json_preserves_missing_data_and_multiline_titles() {
        use macos_desktop::WindowCapabilities;

        let mut focused = window(1, true);
        focused.app_focused = Some(true);
        focused.title = Some("first\nsecond".into());
        focused.capabilities = WindowCapabilities::MOVE | WindowCapabilities::RESIZE;
        let snapshot = Snapshot {
            windows: vec![focused],
            unavailable: vec![WindowId(2)],
            ..Snapshot::default()
        };

        let output = serde_json::to_string_pretty(&snapshot).unwrap();
        let json: serde_json::Value = serde_json::from_str(&output).unwrap();
        assert_eq!(json["windows"][0]["focused"], true);
        assert_eq!(json["windows"][0]["app_focused"], true);
        assert_eq!(json["windows"][0]["title"], "first\nsecond");
        assert_eq!(json["windows"][0]["frame"], serde_json::Value::Null);
        assert_eq!(json["windows"][0]["capabilities"], "MOVE | RESIZE");
        assert_eq!(json["unavailable"][0], 2);
    }

    #[test]
    fn only_global_focus_selects_the_current_window_and_updates_history() {
        let snapshot = |panel_active: bool| {
            let mut panel = window(1, panel_active);
            panel.pid = 42;
            panel.app_focused = Some(true);
            panel.main = Some(false);
            let mut document = window(2, false);
            document.pid = panel.pid;
            document.app_focused = Some(false);
            document.main = Some(true);
            let mut other = window(3, !panel_active);
            other.pid = 43;
            other.app_focused = Some(true);
            other.main = Some(true);
            Snapshot {
                windows: vec![panel, document, other],
                ..Snapshot::default()
            }
        };
        let mut manager = Manager::default();
        manager.update(snapshot(true));
        for (id, global, local, main) in [
            (1, true, true, false),
            (2, false, false, true),
            (3, false, true, true),
        ] {
            let view = manager.window(WindowId(id)).unwrap();
            assert_eq!(view.is_focused(FocusKind::Global), Some(global));
            assert_eq!(view.is_focused(FocusKind::Application), Some(local));
            assert_eq!(view.is_focused(FocusKind::Main), Some(main));
            assert_eq!(view.state.last_focused.is_some(), global);
        }
        assert_eq!(manager.focused().unwrap().observed.id, WindowId(1));
        assert_eq!(manager.focus_history(), [WindowId(1)]);

        manager.update(snapshot(false));
        assert_eq!(manager.focused().unwrap().observed.id, WindowId(3));
        assert_eq!(manager.focus_history(), [WindowId(3), WindowId(1)]);
    }

    /// Run from frontmost Terminal in an interactive session with Accessibility access.
    /// Open two `TextEdit` documents titled `iwm-focus-A` and `iwm-focus-B`. Minimize B.
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "changes keyboard focus and restores a minimized TextEdit window"]
    fn focus_window_live() -> Result<(), WindowError> {
        let mut manager = Manager::default();
        manager.refresh()?;
        assert!(
            manager.applications.values().any(|app| {
                app.active && app.bundle_id.as_deref() == Some("com.apple.Terminal")
            })
        );
        let document = |marker: &str| {
            let mut matches = manager.windows.values().filter(|window| {
                manager.applications[&window.pid].bundle_id.as_deref() == Some("com.apple.TextEdit")
                    && window.title.as_deref().is_some_and(|t| t.contains(marker))
            });
            let id = matches
                .next()
                .unwrap_or_else(|| panic!("missing {marker}"))
                .id;
            assert!(
                matches.next().is_none(),
                "multiple documents match {marker}"
            );
            id
        };
        let a = document("iwm-focus-A");
        let b = document("iwm-focus-B");
        assert_ne!(a, b);
        assert_eq!(manager.windows[&b].minimized, Some(true));

        manager.focus_window(a, FocusPulse::default())?;
        manager.focus_window(b, FocusPulse::On)?;
        assert_eq!(manager.windows[&b].minimized, Some(false));
        manager.focus_window(a, FocusPulse::Off)?;

        let before = manager.focused;
        assert!(matches!(
            manager.focus_window(WindowId(0), FocusPulse::On),
            Err(WindowError::UnknownWindow(WindowId(0)))
        ));
        assert_eq!(manager.focused, before);
        manager.refresh()?;
        assert_eq!(
            manager.windows[&a].is_focused(FocusKind::Application),
            Some(true)
        );
        Ok(())
    }

    #[test]
    fn snapshot_timings_cover_repeats_and_errors_without_logging_titles() {
        let mut output = Vec::new();
        for _ in 0..3 {
            let mut focused = window(1, true);
            focused.title = Some("private document".into());
            timed_snapshot(&mut output, || {
                Ok::<_, ()>(Snapshot {
                    windows: vec![focused],
                    unavailable: vec![WindowId(2)],
                    ..Snapshot::default()
                })
            })
            .unwrap();
        }
        let error = timed_snapshot(&mut output, || Err("denied")).unwrap_err();
        assert_eq!(error, "denied");
        let log = String::from_utf8(output).unwrap();
        assert!(!log.contains("private document"));
        assert_eq!(log.lines().count(), 4);
        for (index, line) in log.lines().enumerate() {
            let (duration, details) = line
                .strip_prefix("iwm snapshot duration_ms=")
                .unwrap()
                .split_once(' ')
                .unwrap();
            assert!(duration.parse::<f64>().unwrap() >= 0.0);
            if index < 3 {
                assert_eq!(details, "apps=0 windows=1 unavailable=1");
            } else {
                assert_eq!(details, "status=error");
            }
        }
    }

    fn positioned_window() -> macos_desktop::Window {
        let mut focused = window(2, true);
        focused.frame = Some(macos_desktop::Rect {
            x: 100.0,
            y: 200.0,
            width: 800.0,
            height: 400.0,
        });
        focused
    }

    #[test]
    fn moves_use_a_quarter_of_the_focused_dimension() {
        let mut manager = Manager::default();
        manager.update(Snapshot {
            windows: vec![window(1, false), positioned_window()],
            ..Snapshot::default()
        });
        for (command, (mid_x, mid_y), (x, y)) in [
            (Command::MoveLeft, (0.0, 200.0), (-100.0, 200.0)),
            (Command::MoveDown, (100.0, 250.0), (100.0, 300.0)),
            (Command::MoveUp, (100.0, 150.0), (100.0, 100.0)),
            (Command::MoveRight, (200.0, 200.0), (300.0, 200.0)),
        ] {
            let movement = manager.action_for(command).unwrap();
            assert_eq!(
                movement.frame(0.5),
                (WindowId(2), WindowAction::Move { x: mid_x, y: mid_y })
            );
            assert_eq!(
                movement.frame(1.0),
                (WindowId(2), WindowAction::Move { x, y })
            );
        }
    }

    #[test]
    fn moves_follow_focus_and_require_a_current_frame() {
        let mut manager = Manager::default();
        manager.update(Snapshot {
            windows: vec![positioned_window()],
            ..Snapshot::default()
        });
        let mut next = window(1, true);
        next.frame = Some(macos_desktop::Rect {
            x: -10.0,
            y: 15.0,
            width: 300.0,
            height: 100.0,
        });
        manager.update(Snapshot {
            windows: vec![next, window(2, false)],
            ..Snapshot::default()
        });
        assert_eq!(
            manager.action_for(Command::MoveUp).unwrap().frame(1.0),
            (WindowId(1), WindowAction::Move { x: -10.0, y: -25.0 })
        );
        manager.update(Snapshot {
            windows: vec![window(1, true)],
            ..Snapshot::default()
        });
        assert!(manager.action_for(Command::MoveUp).is_none());
        manager.update(Snapshot::default());
        assert!(manager.action_for(Command::MoveUp).is_none());
    }

    #[test]
    fn absolute_move_interpolates_both_axes_and_stops_on_rejection() {
        let animation = Manager::default().move_animation;
        let movement = Transition::move_to(&positioned_window(), -50.0, 40.0, animation).unwrap();
        assert_eq!(
            movement.frame(0.5),
            (WindowId(2), WindowAction::Move { x: 25.0, y: 120.0 })
        );
        let mut writes = 0;
        let result = movement.apply(|_, _| {
            writes += 1;
            Err("window closed")
        });
        assert_eq!(result, Err("window closed"));
        assert_eq!(writes, 1);
        assert!(Transition::move_to(&window(2, true), -50.0, 40.0, animation).is_none());
    }

    #[test]
    fn instant_move_writes_only_a_changed_destination() {
        let animation = Animation {
            duration: Duration::ZERO,
            easing: Easing::EaseInOut,
        };
        let focused = positioned_window();
        let mut writes = Vec::new();
        for (x, y) in [(100.0, 200.0), (-50.0, 40.0)] {
            Transition::move_to(&focused, x, y, animation)
                .unwrap()
                .apply(|id, action| {
                    writes.push((id, action));
                    Ok::<_, std::convert::Infallible>(())
                })
                .unwrap();
        }
        assert_eq!(
            writes,
            [(WindowId(2), WindowAction::Move { x: -50.0, y: 40.0 })]
        );
    }

    #[test]
    fn resize_uses_current_focus_and_keeps_height_and_positive_width() {
        let mut manager = Manager::default();
        let mut focused = window(2, true);
        focused.frame = Some(macos_desktop::Rect {
            width: 10.0,
            height: 400.0,
            ..macos_desktop::Rect::default()
        });
        manager.update(Snapshot {
            windows: vec![window(1, false), focused],
            ..Snapshot::default()
        });
        assert_eq!(
            manager
                .action_for(Command::ResizeLeft)
                .map(|resize| resize.frame(1.0)),
            Some((
                WindowId(2),
                WindowAction::Resize {
                    width: 1.0,
                    height: 400.0
                }
            ))
        );

        let mut next = window(1, true);
        next.frame = Some(macos_desktop::Rect {
            width: 600.0,
            height: 300.0,
            ..macos_desktop::Rect::default()
        });
        manager.update(Snapshot {
            windows: vec![next, window(2, false)],
            ..Snapshot::default()
        });
        assert_eq!(
            manager
                .action_for(Command::ResizeRight)
                .map(|resize| resize.frame(1.0)),
            Some((
                WindowId(1),
                WindowAction::Resize {
                    width: 620.0,
                    height: 300.0
                }
            ))
        );
        // On repeat the app may have constrained the previous resize.
        let mut repeated = window(1, true);
        repeated.frame = Some(macos_desktop::Rect {
            width: 610.0,
            height: 300.0,
            ..macos_desktop::Rect::default()
        });
        manager.update(Snapshot {
            windows: vec![repeated],
            ..Snapshot::default()
        });
        assert_eq!(
            manager
                .action_for(Command::ResizeRight)
                .map(|resize| resize.frame(1.0)),
            Some((
                WindowId(1),
                WindowAction::Resize {
                    width: 630.0,
                    height: 300.0
                }
            ))
        );

        manager.update(Snapshot {
            unavailable: vec![WindowId(1)],
            ..Snapshot::default()
        });
        assert!(manager.action_for(Command::ResizeLeft).is_none());
        assert!(manager.action_for(Command::ResizeRight).is_none());
    }

    #[test]
    fn fine_resizes_write_only_the_destination() {
        let mut manager = Manager::default();
        let mut focused = window(1, true);
        focused.frame = Some(macos_desktop::Rect {
            width: 400.0,
            height: 200.0,
            ..macos_desktop::Rect::default()
        });
        manager.update(Snapshot {
            windows: vec![focused],
            ..Snapshot::default()
        });
        for (command, width) in [(Command::ResizeLeft, 380.0), (Command::ResizeRight, 420.0)] {
            let mut writes = Vec::new();
            manager
                .action_for(command)
                .unwrap()
                .apply(|id, action| {
                    writes.push((id, action));
                    Ok::<_, std::convert::Infallible>(())
                })
                .unwrap();
            assert_eq!(
                writes,
                [(
                    WindowId(1),
                    WindowAction::Resize {
                        width,
                        height: 200.0
                    }
                )]
            );
        }
    }

    #[test]
    fn large_resizes_interpolate_both_directions_and_stop_on_a_rejected_frame() {
        let mut manager = Manager::default();
        for (width, command, midpoint) in [
            (400.0, Command::ResizeLeftLarge, 350.0),
            (400.0, Command::ResizeRightLarge, 450.0),
            (1200.0, Command::ResizeLeftLarge, 1050.0),
            (1200.0, Command::ResizeRightLarge, 1350.0),
            (100.0, Command::ResizeRightLarge, 120.0),
            (21.0, Command::ResizeLeftLarge, 11.0),
        ] {
            let mut focused = window(1, true);
            focused.frame = Some(macos_desktop::Rect {
                width,
                height: 200.0,
                ..macos_desktop::Rect::default()
            });
            manager.update(Snapshot {
                windows: vec![focused],
                ..Snapshot::default()
            });
            let resize = manager.action_for(command).unwrap();
            assert_eq!(
                resize.frame(0.5),
                (
                    WindowId(1),
                    WindowAction::Resize {
                        width: midpoint,
                        height: 200.0
                    }
                )
            );
            let mut writes = 0;
            let result = resize.apply(|_, _| {
                writes += 1;
                Err("window closed")
            });
            assert_eq!(result, Err("window closed"));
            assert_eq!(writes, 1);
        }
    }

    #[test]
    fn refresh_preserves_policy_and_clears_closed_windows() {
        let mut manager = Manager::new(WorkspaceId("one".into()));
        manager.update(Snapshot {
            windows: vec![window(1, true), window(2, false)],
            ..Snapshot::default()
        });
        let id = WindowId(1);
        let before = manager.window_state.get_mut(&id).unwrap();
        before.floating = true;
        before.tags.push("work".into());
        let first_seen = before.first_seen;
        let last_focused = before.last_focused;
        manager.active_workspace.id = WorkspaceId("two".into());
        let mut renamed = window(1, true);
        renamed.title = Some("new".into());
        manager.update(Snapshot {
            windows: vec![renamed],
            ..Snapshot::default()
        });
        let after = manager.focused().unwrap();
        assert_eq!(after.observed.title.as_deref(), Some("new"));
        assert_eq!(after.state.first_seen, first_seen);
        assert_eq!(after.state.last_focused, last_focused);
        assert!(after.state.floating);
        assert_eq!(after.state.tags, ["work"]);
        assert_eq!(after.state.workspace_id.0, "one");
        assert!(!manager.window_state.contains_key(&WindowId(2)));
        assert!(!manager.windows.contains_key(&WindowId(2)));
    }

    #[test]
    fn a_failed_read_does_not_close_a_window_or_report_stale_focus() {
        let mut manager = Manager::new(WorkspaceId("one".into()));
        manager.update(Snapshot {
            windows: vec![window(1, true)],
            ..Snapshot::default()
        });
        manager.window_state.get_mut(&WindowId(1)).unwrap().sticky = true;
        manager.update(Snapshot {
            unavailable: vec![WindowId(1)],
            ..Snapshot::default()
        });
        assert!(manager.focused().is_none());
        assert!(!manager.windows.contains_key(&WindowId(1)));
        assert!(manager.window_state[&WindowId(1)].sticky);
        manager.update(Snapshot {
            windows: vec![window(2, true), window(1, false)],
            ..Snapshot::default()
        });
        assert_eq!(manager.focus_history(), [WindowId(2), WindowId(1)]);
        assert!(manager.window(WindowId(1)).unwrap().state.sticky);
        manager.update(Snapshot::default());
        assert!(manager.window_state.is_empty());
        assert!(manager.focus_history().is_empty());
    }
}
