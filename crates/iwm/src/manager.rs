//! Replace desktop observations on each command. Keep iwm preferences by window ID.

use std::collections::HashMap;
use std::time::{Duration, Instant};

#[cfg(any(target_os = "macos", test))]
use macos_desktop::WindowAction;
use macos_desktop::{Application, Snapshot, WindowId};
#[cfg(target_os = "macos")]
use macos_desktop::{Desktop, FocusPulse, WindowError};

use crate::animation::{Animation, Easing};
use crate::hotkeys::Command;
use crate::{FocusKind, Tags, Window, WindowState};

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct WorkspaceId(pub String);

pub use crate::layout::Layout;

#[derive(Debug)]
pub struct Workspace {
    pub id: WorkspaceId,
    pub layout: Layout,
    pub master_ratio: f64,
    /// Windows that share a tag with the view are shown. The others are minimized.
    pub view: Tags,
    pub previous_view: Tags,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Motion {
    Move,
    FineResize,
    LargeResize,
}

/// Plan the unconstrained destination of a move or resize. Other commands have none.
/// Only the live manager animates the change.
pub(crate) fn plan(
    command: Command,
    frame: macos_desktop::Rect,
) -> Option<(macos_desktop::Rect, Motion)> {
    const FINE_STEP: f64 = 20.0;
    let large_step = |dimension: f64| (dimension * 0.25).max(2.0 * FINE_STEP);
    let resize = |delta: f64, motion| {
        let width = (frame.width + delta).max(1.0);
        (macos_desktop::Rect { width, ..frame }, motion)
    };
    let move_to = |x, y| (macos_desktop::Rect { x, y, ..frame }, Motion::Move);
    Some(match command {
        Command::ResizeLeft => resize(-FINE_STEP, Motion::FineResize),
        Command::ResizeRight => resize(FINE_STEP, Motion::FineResize),
        Command::ResizeLeftLarge => resize(-large_step(frame.width), Motion::LargeResize),
        Command::ResizeRightLarge => resize(large_step(frame.width), Motion::LargeResize),
        Command::MoveLeft => move_to(frame.x - large_step(frame.width), frame.y),
        Command::MoveDown => move_to(frame.x, frame.y + large_step(frame.height)),
        Command::MoveUp => move_to(frame.x, frame.y - large_step(frame.height)),
        Command::MoveRight => move_to(frame.x + large_step(frame.width), frame.y),
        _ => return None,
    })
}

#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Copy, Debug)]
enum Change {
    Resize { from: f64, to: f64, height: f64 },
    Move { from: (f64, f64), to: (f64, f64) },
}

#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Copy, Debug)]
pub(crate) struct Transition {
    id: WindowId,
    change: Change,
    animation: Option<Animation>,
}

#[cfg(any(target_os = "macos", test))]
impl Transition {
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

    pub(crate) fn apply<E>(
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

/// One window's part of a layout change.
#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Placement {
    pub(crate) id: WindowId,
    pub(crate) from: macos_desktop::Rect,
    pub(crate) to: macos_desktop::Rect,
}

/// Standard windows that are visible and accept both a position and a size.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn tileable(window: &macos_desktop::Window) -> Option<macos_desktop::Rect> {
    let required =
        macos_desktop::WindowCapabilities::MOVE | macos_desktop::WindowCapabilities::RESIZE;
    // Quartz reports windows of hidden apps and other Spaces as off screen.
    let visible = window.minimized != Some(true)
        && window.quartz.as_ref().is_none_or(|quartz| quartz.on_screen);
    let standard = window.subrole.as_deref() == Some("AXStandardWindow");
    (visible && standard && window.capabilities.contains(required))
        .then_some(window.frame)
        .flatten()
}

/// Animate all windows together. A window that rejects a write keeps its last
/// frame while the others finish. Return the first rejection.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn apply_placements<E>(
    mut placements: Vec<Placement>,
    animation: Animation,
    mut perform: impl FnMut(WindowId, WindowAction) -> Result<(), E>,
) -> Result<(), E> {
    placements.retain(|placement| placement.from != placement.to);
    if placements.is_empty() {
        return Ok(());
    }
    let mut rejection = None;
    animation.animate(|_, progress| {
        // The snapshot already describes the starting frames.
        if progress <= 0.0 {
            return;
        }
        let done = progress >= 1.0;
        let interpolate = |from: f64, to: f64| {
            if done {
                to
            } else {
                from + (to - from) * progress
            }
        };
        placements.retain(|&Placement { id, from, to }| {
            let resize = WindowAction::Resize {
                width: interpolate(from.width, to.width),
                height: interpolate(from.height, to.height),
            };
            let reposition = WindowAction::Move {
                x: interpolate(from.x, to.x),
                y: interpolate(from.y, to.y),
            };
            let mut result = perform(id, resize).and_then(|()| perform(id, reposition));
            // macOS can limit a size to the display at the old position.
            if done && result.is_ok() {
                result = perform(id, resize);
            }
            match result {
                Ok(()) => true,
                Err(error) => {
                    rejection.get_or_insert(error);
                    false
                }
            }
        });
    });
    rejection.map_or(Ok(()), Err)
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
    pub(crate) focus_history: Vec<WindowId>,
    pub(crate) focused: Option<WindowId>,
    /// Tiling order. The first tileable window takes the first tile. New windows go first.
    pub(crate) order: Vec<WindowId>,
    /// The target of the last layout write to each window and the frame seen afterwards.
    /// An app can refuse part of a target, for example below its minimum size.
    pub(crate) settled: HashMap<WindowId, (macos_desktop::Rect, Option<macos_desktop::Rect>)>,
    /// How often in a row each window ignored a request to minimize or restore.
    pub(crate) stubborn: HashMap<WindowId, u8>,
    /// The windows shown when the last synchronization ended.
    #[cfg(target_os = "macos")]
    pub(crate) last_cycle: Vec<WindowId>,
    /// Print acquisition time to stderr, excluding manager updates and window actions.
    #[cfg(target_os = "macos")]
    pub log_snapshot_timing: bool,
    #[cfg(target_os = "macos")]
    pub(crate) desktop: Desktop,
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
                view: Tags::FIRST,
                previous_view: Tags::FIRST,
            },
            resize_animation: animation,
            move_animation: animation,
            applications: HashMap::new(),
            windows: HashMap::new(),
            window_state: HashMap::new(),
            focus_history: Vec::new(),
            focused: None,
            order: Vec::new(),
            settled: HashMap::new(),
            stubborn: HashMap::new(),
            #[cfg(target_os = "macos")]
            last_cycle: Vec::new(),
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

    /// Minimize a window from this manager's observations and refresh the snapshot.
    ///
    /// # Errors
    /// Returns an error if the window is unavailable, minimization fails or refresh fails.
    #[cfg(target_os = "macos")]
    pub fn minimize_window(&mut self, id: WindowId) -> Result<(), WindowError> {
        self.desktop.minimize_window(id)?;
        self.refresh()
    }

    /// Restore a minimized window and fill its display's usable area. Then refresh the snapshot.
    /// Call on the main thread or while the main event loop runs.
    ///
    /// # Errors
    /// Returns an error if the window cannot move or resize, or if display lookup or refresh fails.
    #[cfg(target_os = "macos")]
    pub fn maximize_window(&mut self, id: WindowId) -> Result<(), WindowError> {
        self.desktop.maximize_window(id)?;
        self.refresh()
    }

    /// Minimize the window with keyboard focus in a fresh snapshot.
    ///
    /// # Errors
    /// Returns an error if focus is unknown, the snapshot fails or the app rejects the request.
    #[cfg(target_os = "macos")]
    pub fn minimize_focused(&mut self) -> Result<(), WindowError> {
        self.refresh()?;
        self.minimize_window(self.focused.ok_or(WindowError::NoFocusedWindow)?)
    }

    /// Fill the usable display area with the window that has keyboard focus.
    ///
    /// # Errors
    /// Returns an error if focus is unknown, the snapshot fails or maximization fails.
    #[cfg(target_os = "macos")]
    pub fn maximize_focused(&mut self) -> Result<(), WindowError> {
        self.refresh()?;
        self.maximize_window(self.focused.ok_or(WindowError::NoFocusedWindow)?)
    }

    /// Arrange every visible standard window that can move and resize in the active
    /// workspace's layout. Each window stays on the display that holds most of it.
    /// The focused window takes the first tile.
    /// Call on the main thread or while the main event loop runs.
    ///
    /// # Errors
    /// Returns an error if the snapshot or a display lookup fails. If a window rejects
    /// a change, the other windows still finish and the first rejection is returned.
    #[cfg(target_os = "macos")]
    pub fn apply_layout(&mut self) -> Result<(), WindowError> {
        self.refresh()?;
        let placements = self.placements(Desktop::usable_frame)?;
        apply_placements(placements, self.move_animation, |id, action| {
            self.desktop.perform(id, action)
        })
    }

    /// Choose a layout relative to the last one that this method applied, record
    /// it in `layout::state_path` and arrange the windows as `apply_layout` does.
    ///
    /// # Errors
    /// Returns the `apply_layout` error first. If the windows moved but the layout
    /// could not be recorded, returns the write error.
    #[cfg(target_os = "macos")]
    pub fn select_layout(
        &mut self,
        selection: crate::layout::Selection,
    ) -> Result<Layout, Box<dyn std::error::Error>> {
        let (layout, recorded) =
            crate::layout::select(selection, crate::layout::state_path().as_deref());
        self.active_workspace.layout = layout;
        self.apply_layout()?;
        recorded?;
        Ok(layout)
    }

    /// Group the tiled windows by the usable area of their display, in tiling order.
    #[cfg(any(target_os = "macos", test))]
    pub(crate) fn placements<E>(
        &self,
        mut usable: impl FnMut(macos_desktop::Rect) -> Result<macos_desktop::Rect, E>,
    ) -> Result<Vec<Placement>, E> {
        let mut displays: Vec<(macos_desktop::Rect, Vec<_>)> = Vec::new();
        for (id, from) in self.tiled() {
            let area = usable(from)?;
            match displays.iter_mut().find(|(known, _)| *known == area) {
                Some((_, group)) => group.push((id, from)),
                None => displays.push((area, vec![(id, from)])),
            }
        }
        let ratio = self.active_workspace.master_ratio;
        Ok(displays
            .into_iter()
            .flat_map(|(area, group)| {
                let tiles = self.active_workspace.layout.tiles(area, group.len(), ratio);
                group
                    .into_iter()
                    .zip(tiles)
                    .map(|((id, from), to)| Placement { id, from, to })
            })
            .collect())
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
    pub(crate) fn action_for(&self, command: Command) -> Option<Transition> {
        let window = self.focused()?.observed;
        let frame = window.frame?;
        let (target, motion) = plan(command, frame)?;
        match motion {
            Motion::Move => Transition::move_to(window, target.x, target.y, self.move_animation),
            Motion::FineResize | Motion::LargeResize => Some(Transition {
                id: window.id,
                change: Change::Resize {
                    from: frame.width,
                    to: target.width,
                    height: frame.height,
                },
                animation: matches!(motion, Motion::LargeResize).then_some(self.resize_animation),
            }),
        }
    }

    /// Replace the entire snapshot. An unreadable window keeps its preferences, not its old frame.
    pub fn update(&mut self, snapshot: Snapshot) {
        let now = Instant::now();
        self.applications.clear();
        self.applications
            .extend(snapshot.applications.into_iter().map(|app| (app.pid, app)));
        let mut focused = None;
        let first = self.window_state.is_empty();
        let mut new = Vec::new();
        for window in &snapshot.windows {
            let id = window.id;
            let state = self.window_state.entry(id).or_insert_with(|| {
                new.push(id);
                WindowState::new(
                    self.active_workspace.id.clone(),
                    self.active_workspace.view,
                    now,
                )
            });
            if self.windows.get(&id) != Some(window) {
                state.updated_at = now;
            }
            state.managed |= window.subrole.as_deref() == Some("AXStandardWindow");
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
        // IDs increase in snapshot order, which keeps a first layout stable.
        new.sort_unstable_by_key(|id| id.0);
        self.order.splice(0..0, new);
        self.order.retain(|id| self.window_state.contains_key(id));
        self.settled.retain(|id, _| self.windows.contains_key(id));
        self.stubborn
            .retain(|id, _| self.window_state.contains_key(id));
        if first && let Some(id) = focused {
            self.order.retain(|other| *other != id);
            self.order.insert(0, id);
        }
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

    fn tile(id: u64, focused: bool, x: f64) -> macos_desktop::Window {
        use macos_desktop::WindowCapabilities;

        let mut tile = window(id, focused);
        tile.frame = Some(macos_desktop::Rect {
            x,
            y: 0.0,
            width: 100.0,
            height: 100.0,
        });
        tile.subrole = Some("AXStandardWindow".into());
        tile.capabilities = WindowCapabilities::MOVE | WindowCapabilities::RESIZE;
        tile
    }

    #[test]
    fn layout_tiles_each_display_from_the_focused_window_and_skips_fixed_windows() {
        use macos_desktop::{Rect, WindowCapabilities};

        let left = Rect {
            x: 0.0,
            y: 25.0,
            width: 1000.0,
            height: 800.0,
        };
        let right = Rect { x: 1000.0, ..left };
        let mut minimized = tile(3, false, 20.0);
        minimized.minimized = Some(true);
        let mut fixed = tile(4, false, 30.0);
        fixed.capabilities = WindowCapabilities::MOVE;
        let mut dialog = tile(6, false, 40.0);
        dialog.subrole = Some("AXDialog".into());
        let mut manager = Manager::default();
        manager.update(Snapshot {
            windows: vec![
                tile(1, false, 0.0),
                tile(2, true, 10.0),
                minimized,
                fixed,
                tile(5, false, 1500.0),
                dialog,
            ],
            ..Snapshot::default()
        });

        let usable = |frame: Rect| Ok::<_, ()>(if frame.x < 1000.0 { left } else { right });
        let placed: Vec<_> = manager
            .placements(usable)
            .unwrap()
            .into_iter()
            .map(|placement| (placement.id.0, placement.to))
            .collect();
        let half = Rect {
            width: 500.0,
            ..left
        };
        assert_eq!(
            placed,
            [(2, half), (1, Rect { x: 500.0, ..half }), (5, right)]
        );
        assert_eq!(manager.placements(|_| Err(7)).unwrap_err(), 7);
    }

    #[test]
    fn layout_writes_changed_frames_and_finishes_after_a_rejection() {
        use macos_desktop::Rect;

        let from = Rect {
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 100.0,
        };
        let to = Rect {
            x: 50.0,
            y: 60.0,
            width: 300.0,
            height: 200.0,
        };
        let placements = [(1, to), (2, to), (3, from)]
            .map(|(id, to)| Placement {
                id: WindowId(id),
                from,
                to,
            })
            .to_vec();
        let instant = Animation {
            duration: Duration::ZERO,
            easing: Easing::EaseOut,
        };
        let mut writes = Vec::new();
        let result = apply_placements(placements, instant, |id, action| {
            if id == WindowId(1) {
                return Err("rejected");
            }
            writes.push((id.0, action));
            Ok(())
        });

        let resize = WindowAction::Resize {
            width: 300.0,
            height: 200.0,
        };
        let reposition = WindowAction::Move { x: 50.0, y: 60.0 };
        assert_eq!(result, Err("rejected"));
        assert_eq!(writes, [(2, resize), (2, reposition), (2, resize)]);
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
        before.tags = Tags::single(4).unwrap();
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
        assert_eq!(after.state.tags, Tags::single(4).unwrap());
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
