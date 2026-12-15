//! Preferences and history that macOS does not track.

use std::time::Instant;

use crate::{Tags, WorkspaceId};

/// Whether iwm keeps a window minimized because its tags are out of view.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Hiding {
    /// iwm did not minimize the window. The user still can.
    #[default]
    Shown,
    /// iwm asked the app to minimize the window and has not seen the result.
    Requested,
    /// A snapshot showed the window minimized after the request.
    Hidden,
}

#[derive(Debug)]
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
    pub hiding: Hiding,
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
            hiding: Hiding::Shown,
            first_seen: now,
            updated_at: now,
            last_focused: None,
        }
    }
}
