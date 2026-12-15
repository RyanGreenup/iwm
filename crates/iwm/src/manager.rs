//! Workspace membership and focus history belong to iwm, not to macOS Spaces.

use std::collections::HashMap;
use std::time::Instant;

use macos_desktop::{Application, Snapshot, Window, WindowId};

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

#[derive(Debug)]
pub struct ManagedWindow {
    pub window: Window,
    pub workspace_id: WorkspaceId,
    pub floating: bool,
    pub sticky: bool,
    pub tags: Vec<String>,
    pub first_seen: Instant,
    pub updated_at: Instant,
    pub last_focused: Option<Instant>,
    /// The last scan could not reach this window. Its observations may be stale.
    pub unavailable: bool,
}

#[derive(Debug)]
pub struct Manager {
    pub active_workspace: Workspace,
    pub applications: HashMap<i32, Application>,
    pub windows: HashMap<WindowId, ManagedWindow>,
    focus_history: Vec<WindowId>,
    focused: Option<WindowId>,
}

impl Manager {
    pub fn new(workspace: WorkspaceId) -> Self {
        Self {
            active_workspace: Workspace {
                id: workspace,
                layout: Layout::Fibonacci,
                master_ratio: 0.5,
            },
            applications: HashMap::new(),
            windows: HashMap::new(),
            focus_history: Vec::new(),
            focused: None,
        }
    }

    pub fn focused(&self) -> Option<&ManagedWindow> {
        self.windows.get(&self.focused?)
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
    pub fn refresh(
        &mut self,
        desktop: &mut macos_desktop::Desktop,
    ) -> Result<(), macos_desktop::WindowError> {
        self.update(desktop.snapshot()?);
        Ok(())
    }

    pub fn update(&mut self, snapshot: Snapshot) {
        let now = Instant::now();
        self.applications.clear();
        self.applications
            .extend(snapshot.applications.into_iter().map(|app| (app.pid, app)));
        for managed in self.windows.values_mut() {
            managed.unavailable = true;
        }
        let mut focused = None;
        for window in snapshot.windows {
            let id = window.id;
            if window.focused == Some(true) {
                focused = Some(id);
            }
            if let Some(managed) = self.windows.get_mut(&id) {
                managed.unavailable = false;
                if managed.window != window {
                    managed.window = window;
                    managed.updated_at = now;
                }
            } else {
                self.windows.insert(
                    id,
                    ManagedWindow {
                        window,
                        workspace_id: self.active_workspace.id.clone(),
                        floating: false,
                        sticky: false,
                        tags: Vec::new(),
                        first_seen: now,
                        updated_at: now,
                        last_focused: None,
                        unavailable: false,
                    },
                );
            }
        }
        self.windows
            .retain(|id, managed| !managed.unavailable || snapshot.unavailable.contains(id));
        self.focus_history
            .retain(|id| self.windows.contains_key(id));
        if focused != self.focused
            && let Some(id) = focused
        {
            if let Some(window) = self.windows.get_mut(&id) {
                window.last_focused = Some(now);
            }
            self.focus_history.retain(|previous| *previous != id);
            self.focus_history.insert(0, id);
        }
        self.focused = focused;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(id: u64, focused: bool) -> Window {
        Window {
            id: WindowId(id),
            focused: Some(focused),
            ..Window::default()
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
        let before = manager.windows.get_mut(&id).unwrap();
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
        assert_eq!(after.window.title.as_deref(), Some("new"));
        assert_eq!(after.first_seen, first_seen);
        assert_eq!(after.last_focused, last_focused);
        assert!(after.floating);
        assert_eq!(after.tags, ["work"]);
        assert_eq!(after.workspace_id.0, "one");
        assert!(!manager.windows.contains_key(&WindowId(2)));
    }

    #[test]
    fn a_failed_read_does_not_close_a_window_or_report_stale_focus() {
        let mut manager = Manager::new(WorkspaceId("one".into()));
        manager.update(Snapshot {
            windows: vec![window(1, true)],
            ..Snapshot::default()
        });
        manager.update(Snapshot {
            unavailable: vec![WindowId(1)],
            ..Snapshot::default()
        });
        assert!(manager.focused().is_none());
        assert!(manager.windows[&WindowId(1)].unavailable);
        manager.update(Snapshot {
            windows: vec![window(2, true), window(1, false)],
            ..Snapshot::default()
        });
        assert_eq!(manager.focus_history(), [WindowId(2), WindowId(1)]);
        assert!(!manager.windows[&WindowId(1)].unavailable);
        manager.update(Snapshot::default());
        assert!(manager.focus_history().is_empty());
    }
}
