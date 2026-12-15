//! Preferences and history that macOS does not track.

use std::time::Instant;

use crate::WorkspaceId;

#[derive(Debug)]
pub struct WindowState {
    pub workspace_id: WorkspaceId,
    pub floating: bool,
    pub sticky: bool,
    pub tags: Vec<String>,
    pub first_seen: Instant,
    pub updated_at: Instant,
    pub last_focused: Option<Instant>,
}

impl WindowState {
    pub(crate) fn new(workspace_id: WorkspaceId, now: Instant) -> Self {
        Self {
            workspace_id,
            floating: false,
            sticky: false,
            tags: Vec::new(),
            first_seen: now,
            updated_at: now,
            last_focused: None,
        }
    }
}
