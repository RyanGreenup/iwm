//! Tags, tiling order and focus for the running window manager.
//!
//! A window out of view is minimized. iwm restores it when its tag comes back
//! into view. A window that the user minimized stays out of the layout.

#[cfg(target_os = "macos")]
use macos_desktop::{Desktop, FocusPulse, WindowAction, WindowError};
#[cfg(any(target_os = "macos", test))]
use macos_desktop::{Rect, WindowCapabilities, WindowId};

#[cfg(any(target_os = "macos", test))]
use crate::hotkeys::Command;
#[cfg(target_os = "macos")]
use crate::manager::apply_placements;
#[cfg(any(target_os = "macos", test))]
use crate::manager::{Placement, Transition, tileable};
#[cfg(any(target_os = "macos", test))]
use crate::{Hiding, Layout, Manager, Tags};

/// Whether the manager keeps running after a command.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Flow {
    Continue,
    Quit,
}

/// What the desktop must do after a command changed the manager's state.
#[cfg(any(target_os = "macos", test))]
#[derive(Debug)]
pub(crate) enum Followup {
    None,
    Focus(WindowId),
    Close(WindowId),
    Geometry(Transition),
    Quit,
}

/// A window that ignores this many requests in a row keeps its state.
#[cfg(any(target_os = "macos", test))]
const PATIENCE: u8 = 3;

#[cfg(any(target_os = "macos", test))]
fn neighbor(list: &[WindowId], current: Option<WindowId>, forward: bool) -> Option<WindowId> {
    let Some(index) = current.and_then(|id| list.iter().position(|other| *other == id)) else {
        return list.first().copied();
    };
    let step = if forward { 1 } else { list.len() - 1 };
    Some(list[(index + step) % list.len()])
}

#[cfg(any(target_os = "macos", test))]
impl Manager {
    /// Tags apply to standard windows. Dialogs and panels stay where they are.
    fn managed(&self, id: WindowId) -> bool {
        self.window_state
            .get(&id)
            .is_some_and(|state| state.managed)
    }

    fn shown(&self, id: WindowId) -> bool {
        self.window_state
            .get(&id)
            .is_some_and(|state| state.sticky || state.tags.intersects(self.active_workspace.view))
    }

    /// Windows that take a tile, with their current frames, in tiling order.
    pub(crate) fn tiled(&self) -> Vec<(WindowId, Rect)> {
        self.order
            .iter()
            .filter_map(|&id| {
                let floating = self.window_state.get(&id)?.floating;
                let frame = tileable(self.windows.get(&id)?)?;
                (!floating && self.shown(id)).then_some((id, frame))
            })
            .collect()
    }

    /// Windows that focus commands step through, in tiling order.
    fn cycle(&self) -> Vec<WindowId> {
        self.order
            .iter()
            .copied()
            .filter(|&id| {
                self.shown(id)
                    && self.managed(id)
                    && self.windows.get(&id).is_some_and(|window| {
                        window.minimized != Some(true) && window.frame.is_some()
                    })
            })
            .collect()
    }

    fn set_view(&mut self, view: Tags) {
        let workspace = &mut self.active_workspace;
        if workspace.view != view {
            workspace.previous_view = std::mem::replace(&mut workspace.view, view);
        }
    }

    /// The focused window if tags apply to it.
    fn focused_managed(&self) -> Option<WindowId> {
        self.focused.filter(|id| self.managed(*id))
    }

    /// Change tags, order and layout settings. Return what the desktop must do next.
    pub(crate) fn transition(&mut self, command: Command) -> Followup {
        use Command as C;

        let tag = command.tag().and_then(Tags::single);
        let focused = self.focused_managed();
        match command {
            C::FocusNext | C::FocusPrevious => {
                let forward = command == C::FocusNext;
                return neighbor(&self.cycle(), self.focused, forward)
                    .map_or(Followup::None, Followup::Focus);
            }
            C::SwapNext | C::SwapPrevious => {
                let tiled: Vec<_> = self.tiled().into_iter().map(|(id, _)| id).collect();
                let position = |id| self.order.iter().position(|other| *other == id);
                if let Some(id) = focused.filter(|id| tiled.contains(id))
                    && let Some(other) = neighbor(&tiled, Some(id), command == C::SwapNext)
                    && let (Some(a), Some(b)) = (position(id), position(other))
                {
                    self.order.swap(a, b);
                }
            }
            C::Zoom => {
                let tiled = self.tiled();
                let first = tiled.first().map(|(id, _)| *id);
                let promoted = if focused == first {
                    tiled.get(1).map(|(id, _)| *id)
                } else {
                    focused.filter(|id| tiled.iter().any(|(other, _)| other == id))
                };
                if let Some(id) = promoted {
                    self.order.retain(|other| *other != id);
                    self.order.insert(0, id);
                    return Followup::Focus(id);
                }
            }
            C::GrowMaster | C::ShrinkMaster => {
                let step = if command == C::GrowMaster { 5.0 } else { -5.0 };
                let percent = (self.active_workspace.master_ratio * 100.0 + step).round();
                self.active_workspace.master_ratio = percent.clamp(10.0, 90.0) / 100.0;
            }
            C::ToggleMonocle => {
                self.active_workspace.layout = match self.active_workspace.layout {
                    Layout::Monocle => Layout::Fibonacci,
                    _ => Layout::Monocle,
                };
            }
            C::ToggleFloating => {
                if let Some(state) = focused.and_then(|id| self.window_state.get_mut(&id)) {
                    state.floating = !state.floating;
                }
            }
            C::Close => return focused.map_or(Followup::None, Followup::Close),
            C::View(_) => {
                if let Some(tag) = tag {
                    self.set_view(tag);
                }
            }
            C::ToggleView(_) => {
                if let Some(view) = tag.and_then(|tag| self.active_workspace.view.toggled(tag)) {
                    self.set_view(view);
                }
            }
            C::ViewAll => self.set_view(Tags::ALL),
            C::ViewPrevious => self.set_view(self.active_workspace.previous_view),
            C::Tag(_) | C::ToggleTag(_) | C::TagAll => {
                if let Some(state) = focused.and_then(|id| self.window_state.get_mut(&id)) {
                    let tags = match command {
                        C::Tag(_) => tag,
                        C::ToggleTag(_) => tag.and_then(|tag| state.tags.toggled(tag)),
                        _ => Some(Tags::ALL),
                    };
                    state.tags = tags.unwrap_or(state.tags);
                }
            }
            C::Quit => return Followup::Quit,
            _ => {
                // A tiled window would return to its tile on the next layout.
                if let Some(transition) = self.action_for(command) {
                    if let Some(state) = self.focused.and_then(|id| self.window_state.get_mut(&id))
                    {
                        state.floating = true;
                    }
                    return Followup::Geometry(transition);
                }
            }
        }
        Followup::None
    }

    /// Windows to minimize (`true`) or restore (`false`) so that the desktop matches the view.
    /// If the user restored a hidden window, the view changes to its tags first.
    pub(crate) fn visibility(&mut self) -> Vec<(WindowId, bool)> {
        let hiding = |manager: &Self, id| manager.window_state.get(&id).map(|state| state.hiding);
        let minimized = |manager: &Self, id| manager.windows.get(&id).and_then(|w| w.minimized);
        let restored = self.order.iter().copied().find(|&id| {
            hiding(self, id) == Some(Hiding::Hidden)
                && minimized(self, id) == Some(false)
                && !self.shown(id)
        });
        if let Some(tags) = restored.and_then(|id| Some(self.window_state.get(&id)?.tags)) {
            self.set_view(tags);
        }
        let mut changes = Vec::new();
        for id in self.order.clone() {
            let Some(window) = self.windows.get(&id).filter(|_| self.managed(id)) else {
                continue;
            };
            let (shown, minimized) = (self.shown(id), window.minimized);
            let can_minimize = window.capabilities.contains(WindowCapabilities::MINIMIZE);
            let stubborn = self
                .stubborn
                .get(&id)
                .is_some_and(|count| *count >= PATIENCE);
            let Some(state) = self.window_state.get_mut(&id) else {
                continue;
            };
            match (shown, minimized) {
                (false, Some(false)) if can_minimize && !stubborn => changes.push((id, true)),
                (false, Some(true)) if state.hiding == Hiding::Requested => {
                    state.hiding = Hiding::Hidden;
                }
                (true, Some(true)) if state.hiding != Hiding::Shown && !stubborn => {
                    changes.push((id, false));
                }
                (true, Some(false)) => state.hiding = Hiding::Shown,
                _ => {}
            }
        }
        // Show the new view before the old one leaves.
        changes.sort_by_key(|(_, minimize)| *minimize);
        changes
    }

    /// Record what a snapshot shows after a request to minimize or restore `id`.
    /// A busy app can report an error for a request that it still carries out,
    /// so only the observation counts.
    pub(crate) fn observe_request(&mut self, id: WindowId, minimize: bool) -> bool {
        let observed = self.windows.get(&id).and_then(|window| window.minimized);
        let Some(state) = self.window_state.get_mut(&id) else {
            return false;
        };
        match (minimize, observed) {
            (true, Some(true)) => state.hiding = Hiding::Hidden,
            (true, _) => state.hiding = Hiding::Requested,
            (false, Some(false)) => state.hiding = Hiding::Shown,
            (false, _) => {}
        }
        if observed == Some(!minimize) {
            *self.stubborn.entry(id).or_default() += 1;
        } else if observed.is_some() {
            self.stubborn.remove(&id);
        }
        observed == Some(minimize)
    }

    /// Keep the placements that still need a write.
    ///
    /// A timer tick leaves a window alone if its target did not change, so that it
    /// does not fight the user's mouse. A command also returns moved windows to their tiles.
    pub(crate) fn pending(&mut self, placements: Vec<Placement>, force: bool) -> Vec<Placement> {
        placements
            .into_iter()
            .filter(|&Placement { id, from, to }| {
                let Some((_, result)) = self
                    .settled
                    .get_mut(&id)
                    .filter(|(target, _)| *target == to)
                else {
                    return from != to;
                };
                // The first observation after a write shows how much of it the app accepted.
                let accepted = *result.get_or_insert(from);
                force && from != accepted && from != to
            })
            .collect()
    }

    /// The window to focus when the focused one went out of view or closed.
    fn focus_candidate(&self, cycle: &[WindowId]) -> Option<WindowId> {
        let usable = self.focused.is_some_and(|id| {
            self.windows.get(&id).is_some_and(|window| {
                window.minimized != Some(true) && (!self.managed(id) || self.shown(id))
            })
        });
        if usable {
            return None;
        }
        self.focus_history
            .iter()
            .copied()
            .find(|id| cycle.contains(id))
            .or_else(|| cycle.first().copied())
    }

    /// One line that describes the view, the layout and the window lists.
    pub fn status(&self) -> String {
        let ids = |list: Vec<WindowId>| {
            let list: Vec<_> = list.iter().map(|id| id.0.to_string()).collect();
            list.join(",")
        };
        let mut hidden: Vec<_> = self
            .window_state
            .iter()
            .filter(|(_, state)| state.hiding != Hiding::Shown)
            .map(|(id, _)| *id)
            .collect();
        hidden.sort_unstable_by_key(|id| id.0);
        format!(
            "view={} layout={:?} ratio={:.2} focused={} tiled=[{}] shown=[{}] hidden=[{}]",
            self.active_workspace.view,
            self.active_workspace.layout,
            self.active_workspace.master_ratio,
            self.focused
                .map_or_else(|| "none".into(), |id| id.0.to_string()),
            ids(self.tiled().into_iter().map(|(id, _)| id).collect()),
            ids(self.cycle()),
            ids(hidden),
        )
    }
}

#[cfg(target_os = "macos")]
impl Manager {
    /// Take the first snapshot, tile the windows in view and hide the others.
    /// Call while the main event loop runs.
    ///
    /// # Errors
    /// Returns the first failure. The other windows are still arranged.
    pub fn start(&mut self) -> Result<(), WindowError> {
        self.refresh()?;
        self.sync(true, None)
    }

    /// Run one shortcut command on a fresh snapshot, then update visibility, layout and focus.
    /// Call while the main event loop runs.
    ///
    /// # Errors
    /// Returns the first failure. The remaining steps still run where possible.
    pub fn handle(&mut self, command: Command) -> Result<Flow, WindowError> {
        self.refresh()?;
        let mut focus = None;
        match self.transition(command) {
            Followup::Quit => return Ok(Flow::Quit),
            Followup::Focus(id) => focus = Some(id),
            Followup::Close(id) => self.desktop.perform(id, WindowAction::Close)?,
            Followup::Geometry(transition) => {
                transition.apply(|id, action| self.desktop.perform(id, action))?;
            }
            Followup::None => {}
        }
        self.sync(true, focus)?;
        Ok(Flow::Continue)
    }

    /// Notice windows that opened, closed or left the Dock since the last snapshot.
    /// Call while the main event loop runs.
    ///
    /// # Errors
    /// Returns the first failure. The remaining steps still run where possible.
    pub fn tick(&mut self) -> Result<(), WindowError> {
        self.refresh()?;
        self.sync(false, None)
    }

    /// Restore every window that iwm minimized and show all tags.
    ///
    /// # Errors
    /// Returns the first window that did not confirm the change.
    pub fn release(&mut self) -> Result<(), WindowError> {
        self.set_view(Tags::ALL);
        let mut result = Ok(());
        // A busy app can ignore a request. Leave no window behind.
        for _ in 0..PATIENCE {
            let changes: Vec<_> = self
                .window_state
                .iter()
                .filter(|(_, state)| state.hiding != Hiding::Shown)
                .map(|(id, _)| (*id, false))
                .collect();
            if changes.is_empty() {
                return Ok(());
            }
            result = self
                .desktop
                .set_minimized(&changes)
                .into_iter()
                .collect::<Result<(), _>>();
            self.refresh()?;
            for (id, _) in changes {
                self.observe_request(id, false);
            }
        }
        result
    }

    fn sync(&mut self, force: bool, focus: Option<WindowId>) -> Result<(), WindowError> {
        let mut failure = None;
        let changes = self.visibility();
        if !changes.is_empty() {
            let results = self.desktop.set_minimized(&changes);
            self.refresh()?;
            for (&(id, minimize), result) in changes.iter().zip(results) {
                if !self.observe_request(id, minimize)
                    && let Err(error) = result
                {
                    failure.get_or_insert(error);
                }
            }
        }

        let placements = self.placements(Desktop::usable_frame)?;
        let placements = self.pending(placements, force);
        for placement in &placements {
            self.settled.insert(placement.id, (placement.to, None));
        }
        let moved = apply_placements(placements, self.move_animation, |id, action| {
            self.desktop.perform(id, action)
        });
        if let Err(error) = moved {
            failure.get_or_insert(error);
        }

        let cycle = self.cycle();
        let refocus = force || cycle != self.last_cycle || !changes.is_empty();
        let target = focus
            .filter(|id| cycle.contains(id))
            .or_else(|| refocus.then(|| self.focus_candidate(&cycle)).flatten());
        self.last_cycle = cycle;
        if let Some(id) = target
            && self.focused != Some(id)
        {
            match self.desktop.focus_window(id, FocusPulse::On) {
                Ok(()) => self.refresh()?,
                Err(error) => {
                    failure.get_or_insert(error);
                }
            }
        }
        failure.map_or(Ok(()), Err)
    }
}

#[cfg(test)]
mod tests {
    use macos_desktop::Snapshot;

    use super::*;

    const AREA: Rect = Rect {
        x: 0.0,
        y: 25.0,
        width: 1000.0,
        height: 800.0,
    };

    fn window(id: u64, focused: bool, minimized: bool) -> macos_desktop::Window {
        macos_desktop::Window {
            id: WindowId(id),
            focused: Some(focused),
            minimized: Some(minimized),
            frame: Some(Rect {
                x: 10.0,
                y: 50.0,
                width: 300.0,
                height: 200.0,
            }),
            subrole: Some("AXStandardWindow".into()),
            capabilities: WindowCapabilities::all(),
            ..macos_desktop::Window::default()
        }
    }

    /// Windows in ID order. `focused` names the window with focus. Negative IDs are minimized.
    fn observe(manager: &mut Manager, focused: u64, ids: &[i64]) {
        let windows = ids
            .iter()
            .map(|id| window(id.unsigned_abs(), id.unsigned_abs() == focused, *id < 0))
            .collect();
        manager.update(Snapshot {
            windows,
            ..Snapshot::default()
        });
    }

    fn tiled(manager: &Manager) -> Vec<u64> {
        manager.tiled().into_iter().map(|(id, _)| id.0).collect()
    }

    fn changes(manager: &mut Manager) -> Vec<(u64, bool)> {
        let changes = manager.visibility();
        changes.into_iter().map(|(id, hide)| (id.0, hide)).collect()
    }

    /// Apply the visibility changes as the desktop would and report them.
    fn settle(manager: &mut Manager, focused: u64) -> Vec<(u64, bool)> {
        let changes = manager.visibility();
        let mut ids: Vec<i64> = manager.order.iter().map(|id| id.0.cast_signed()).collect();
        ids.sort_unstable();
        for id in &mut ids {
            let key = WindowId(id.unsigned_abs());
            let change = changes.iter().find(|(changed, _)| *changed == key);
            let minimized = change.map_or(manager.windows[&key].minimized == Some(true), |c| c.1);
            if minimized {
                *id = -*id;
            }
        }
        observe(manager, focused, &ids);
        for (id, minimize) in &changes {
            assert!(manager.observe_request(*id, *minimize));
        }
        changes.into_iter().map(|(id, hide)| (id.0, hide)).collect()
    }

    #[test]
    fn new_windows_take_the_first_tile_and_the_first_snapshot_starts_at_focus() {
        let mut manager = Manager::default();
        observe(&mut manager, 2, &[1, 2, 3]);
        assert_eq!(tiled(&manager), [2, 1, 3]);
        observe(&mut manager, 2, &[1, 2, 3, 5, 4]);
        assert_eq!(tiled(&manager), [4, 5, 2, 1, 3]);
        observe(&mut manager, 4, &[1, 3, 4, -5]);
        assert_eq!(tiled(&manager), [4, 1, 3]);
        assert_eq!(manager.visibility(), []);
    }

    #[test]
    fn focus_steps_through_the_order_and_wraps() {
        let mut manager = Manager::default();
        observe(&mut manager, 1, &[1, 2, 3]);
        let focus = |manager: &mut Manager, command| match manager.transition(command) {
            Followup::Focus(id) => id.0,
            other => panic!("unexpected {other:?}"),
        };
        assert_eq!(focus(&mut manager, Command::FocusNext), 2);
        assert_eq!(focus(&mut manager, Command::FocusPrevious), 3);
        observe(&mut manager, 3, &[1, 2, 3]);
        assert_eq!(focus(&mut manager, Command::FocusNext), 1);
        observe(&mut manager, 0, &[1, 2, 3]);
        assert_eq!(focus(&mut manager, Command::FocusPrevious), 1);
    }

    #[test]
    fn swap_and_zoom_reorder_the_tiles() {
        let mut manager = Manager::default();
        observe(&mut manager, 1, &[1, 2, 3]);
        assert!(matches!(
            manager.transition(Command::SwapNext),
            Followup::None
        ));
        assert_eq!(tiled(&manager), [2, 1, 3]);
        manager.transition(Command::SwapNext);
        assert_eq!(tiled(&manager), [2, 3, 1]);
        // The last tile wraps around to the first.
        manager.transition(Command::SwapNext);
        assert_eq!(tiled(&manager), [1, 3, 2]);
        manager.transition(Command::SwapPrevious);
        assert_eq!(tiled(&manager), [2, 3, 1]);

        assert!(matches!(
            manager.transition(Command::Zoom),
            Followup::Focus(WindowId(1))
        ));
        assert_eq!(tiled(&manager), [1, 2, 3]);
        // Zoom on the first tile promotes the second one, as in dwm.
        assert!(matches!(
            manager.transition(Command::Zoom),
            Followup::Focus(WindowId(2))
        ));
        assert_eq!(tiled(&manager), [2, 1, 3]);
    }

    #[test]
    fn a_view_minimizes_other_tags_and_restores_its_own_windows() {
        let mut manager = Manager::default();
        observe(&mut manager, 2, &[1, 2, 3]);
        manager.transition(Command::Tag(2));
        assert_eq!(settle(&mut manager, 1), [(2, true)]);
        assert_eq!(tiled(&manager), [1, 3]);
        assert_eq!(settle(&mut manager, 1), []);

        manager.transition(Command::View(2));
        assert_eq!(settle(&mut manager, 2), [(2, false), (1, true), (3, true)]);
        assert_eq!(tiled(&manager), [2]);

        manager.transition(Command::ToggleView(1));
        assert_eq!(settle(&mut manager, 2), [(1, false), (3, false)]);
        assert_eq!(tiled(&manager), [2, 1, 3]);
        // The last tag of a view cannot be removed.
        manager.transition(Command::View(3));
        manager.transition(Command::ToggleView(3));
        assert_eq!(manager.active_workspace.view, Tags::single(3).unwrap());
        manager.transition(Command::ViewPrevious);
        assert_eq!(manager.active_workspace.view.to_string(), "1,2");
        manager.transition(Command::ViewAll);
        manager.transition(Command::View(0));
        assert_eq!(manager.active_workspace.view, Tags::ALL);
    }

    #[test]
    fn windows_can_carry_several_tags_and_new_windows_take_the_view() {
        let mut manager = Manager::default();
        observe(&mut manager, 1, &[1, 2]);
        manager.transition(Command::ToggleTag(3));
        manager.transition(Command::View(3));
        assert_eq!(settle(&mut manager, 1), [(2, true)]);
        observe(&mut manager, 4, &[1, -2, 4]);
        assert_eq!(manager.window_state[&WindowId(4)].tags.to_string(), "3");
        manager.transition(Command::TagAll);
        manager.transition(Command::View(1));
        assert_eq!(settle(&mut manager, 4), [(2, false)]);
        assert_eq!(tiled(&manager), [4, 1, 2]);
        manager.transition(Command::ToggleTag(1));
        manager.transition(Command::Tag(1));
        manager.transition(Command::ToggleTag(1));
        assert_eq!(manager.window_state[&WindowId(4)].tags, Tags::FIRST);
    }

    #[test]
    fn the_view_follows_a_hidden_window_that_the_user_restores() {
        let mut manager = Manager::default();
        observe(&mut manager, 2, &[1, 2, -3]);
        manager.transition(Command::Tag(5));
        assert_eq!(settle(&mut manager, 1), [(2, true)]);
        // The user minimized window 3. It is not iwm's to restore.
        observe(&mut manager, 2, &[1, 2, -3]);
        assert_eq!(settle(&mut manager, 2), [(1, true)]);
        assert_eq!(manager.active_workspace.view, Tags::single(5).unwrap());
        assert_eq!(manager.window_state[&WindowId(2)].hiding, Hiding::Shown);
        assert_eq!(tiled(&manager), [2]);
    }

    #[test]
    fn a_busy_app_does_not_lose_a_hidden_window() {
        let mut manager = Manager::default();
        observe(&mut manager, 1, &[1, 2]);
        manager.transition(Command::View(2));
        assert_eq!(changes(&mut manager), [(1, true), (2, true)]);
        // Window 1 is minimized. Window 2 still shows and the app did not answer for it.
        observe(&mut manager, 0, &[-1, 2]);
        assert!(manager.observe_request(WindowId(1), true));
        manager.windows.remove(&WindowId(2));
        assert!(!manager.observe_request(WindowId(2), true));
        assert_eq!(manager.window_state[&WindowId(2)].hiding, Hiding::Requested);
        // A slow minimize is not a window that the user restored.
        observe(&mut manager, 0, &[-1, 2]);
        assert_eq!(changes(&mut manager), [(2, true)]);
        assert_eq!(manager.active_workspace.view, Tags::single(2).unwrap());
        observe(&mut manager, 0, &[-1, -2]);
        assert_eq!(manager.visibility(), []);
        assert_eq!(manager.window_state[&WindowId(2)].hiding, Hiding::Hidden);

        manager.transition(Command::View(1));
        assert_eq!(changes(&mut manager), [(1, false), (2, false)]);
        // A window that ignores three requests in a row is left alone.
        for _ in 0..3 {
            assert!(!manager.observe_request(WindowId(2), false));
        }
        assert_eq!(changes(&mut manager), [(1, false)]);
    }

    #[test]
    fn minimized_windows_stay_managed_when_macos_calls_them_dialogs() {
        let mut manager = Manager::default();
        observe(&mut manager, 1, &[1, 2]);
        manager.transition(Command::Tag(2));
        assert_eq!(settle(&mut manager, 2), [(1, true)]);
        manager.transition(Command::View(2));
        let mut windows = vec![window(1, false, true), window(2, true, false)];
        windows[0].subrole = Some("AXDialog".into());
        manager.update(Snapshot {
            windows,
            ..Snapshot::default()
        });
        assert_eq!(changes(&mut manager), [(1, false), (2, true)]);
    }

    #[test]
    fn floating_monocle_and_ratio_change_the_layout() {
        let mut manager = Manager::default();
        observe(&mut manager, 1, &[1, 2, 3]);
        let targets = |manager: &Manager| -> Vec<(u64, Rect)> {
            let placements = manager.placements(|_| Ok::<_, ()>(AREA)).unwrap();
            placements.into_iter().map(|p| (p.id.0, p.to)).collect()
        };
        let first = |width| Rect { width, ..AREA };
        manager.transition(Command::GrowMaster);
        assert_eq!(targets(&manager)[0], (1, first(550.0)));
        for _ in 0..20 {
            manager.transition(Command::ShrinkMaster);
        }
        assert_eq!(targets(&manager)[0], (1, first(100.0)));

        manager.transition(Command::ToggleMonocle);
        assert_eq!(targets(&manager), [(1, AREA), (2, AREA), (3, AREA)]);
        manager.transition(Command::ToggleFloating);
        assert_eq!(targets(&manager), [(2, AREA), (3, AREA)]);
        manager.transition(Command::ToggleFloating);
        manager.transition(Command::ToggleMonocle);

        // A manual move takes the window out of the tiles.
        manager.move_animation.duration = std::time::Duration::ZERO;
        let Followup::Geometry(transition) = manager.transition(Command::MoveLeft) else {
            panic!("expected a move");
        };
        let mut moved = Vec::new();
        let Ok(()) = transition.apply(|id, _| {
            moved.push(id.0);
            Ok::<_, std::convert::Infallible>(())
        });
        assert_eq!(moved, [1]);
        assert_eq!(tiled(&manager), [2, 3]);
        assert!(matches!(
            manager.transition(Command::Close),
            Followup::Close(WindowId(1))
        ));
        assert!(matches!(manager.transition(Command::Quit), Followup::Quit));
    }

    #[test]
    fn focus_returns_to_the_most_recent_window_in_view() {
        let mut manager = Manager::default();
        observe(&mut manager, 1, &[1, 2, 3]);
        observe(&mut manager, 3, &[1, 2, 3]);
        observe(&mut manager, 2, &[1, 2, 3]);
        assert_eq!(manager.focus_candidate(&manager.cycle()), None);
        // The focused window closed.
        observe(&mut manager, 0, &[1, 3]);
        assert_eq!(manager.focus_candidate(&manager.cycle()), Some(WindowId(3)));
        // The focused window left the view.
        observe(&mut manager, 3, &[1, 3]);
        manager.transition(Command::Tag(2));
        assert_eq!(manager.focus_candidate(&manager.cycle()), Some(WindowId(1)));
        manager.transition(Command::View(4));
        assert_eq!(manager.focus_candidate(&manager.cycle()), None);
    }

    #[test]
    fn a_tick_leaves_settled_windows_alone_and_a_command_returns_them() {
        let mut manager = Manager::default();
        let from = Rect { x: 1.0, ..AREA };
        let placement = |from| Placement {
            id: WindowId(1),
            from,
            to: AREA,
        };
        assert_eq!(manager.pending(vec![placement(from)], false).len(), 1);
        assert_eq!(manager.pending(vec![placement(AREA)], true).len(), 0);

        // The app accepted only part of the target.
        manager.settled.insert(WindowId(1), (AREA, None));
        assert_eq!(manager.pending(vec![placement(from)], true).len(), 0);
        assert_eq!(manager.pending(vec![placement(from)], true).len(), 0);
        // The user dragged the window.
        let dragged = Rect { x: 300.0, ..AREA };
        assert_eq!(manager.pending(vec![placement(dragged)], false).len(), 0);
        assert_eq!(manager.pending(vec![placement(dragged)], true).len(), 1);
        // A new target always applies.
        manager.settled.insert(WindowId(1), (from, Some(from)));
        assert_eq!(manager.pending(vec![placement(from)], false).len(), 1);
    }
}
