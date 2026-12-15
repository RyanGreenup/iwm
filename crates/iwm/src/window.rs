use crate::WindowState;

/// A current observation and its iwm preferences, joined by window ID.
/// A new snapshot invalidates this view.
#[derive(Clone, Copy, Debug)]
pub struct Window<'a> {
    pub observed: &'a macos_desktop::Window,
    pub state: &'a WindowState,
}
