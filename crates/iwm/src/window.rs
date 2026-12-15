use crate::{FocusKind, WindowState};

/// A current observation and its iwm preferences, joined by window ID.
/// A new snapshot invalidates this view.
#[derive(Clone, Copy, Debug)]
pub struct Window<'a> {
    pub observed: &'a macos_desktop::Window,
    pub state: &'a WindowState,
}

impl Window<'_> {
    /// Return the last snapshot's focus state, which can differ from live focus.
    /// `None` means unknown. `Some(false)` rules out only the requested [`FocusKind`].
    pub fn is_focused(&self, kind: FocusKind) -> Option<bool> {
        self.observed.is_focused(kind)
    }
}
