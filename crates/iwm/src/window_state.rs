//! Preferences and history that macOS does not track.

use std::time::Instant;

use crate::{Tags, WorkspaceId};

#[derive(Debug)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "Independent facts about a window, not a state machine"
)]
pub struct WindowState {
    pub workspace_id: WorkspaceId,
    /// A floating window keeps its own frame when the others are tiled.
    pub floating: bool,
    /// A sticky window shows in every view.
    pub sticky: bool,
    pub tags: Tags,
    /// True once the window reported the standard-window subrole. macOS reports
    /// a minimized or hidden standard window as a dialog, so the flag never resets.
    pub managed: bool,
    /// True while iwm keeps the window minimized because its tags are out of view.
    pub hidden: bool,
    pub first_seen: Instant,
    pub updated_at: Instant,
    pub last_focused: Option<Instant>,
}

impl WindowState {
    pub(crate) fn new(workspace_id: WorkspaceId, tags: Tags, now: Instant) -> Self {
        Self {
            workspace_id,
            floating: false,
            sticky: false,
            tags,
            managed: false,
            hidden: false,
            first_seen: now,
            updated_at: now,
            last_focused: None,
        }
    }
}
