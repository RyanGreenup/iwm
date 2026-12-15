//! Default keyboard shortcuts for the window manager.

use macos_desktop::{Action, Binding, KeyCode, Modifiers};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Mode {
    #[default]
    Normal,
    Resize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Command {
    ResizeLeft,
    ResizeRight,
}

/// Command+R enters resize mode. Escape returns to normal mode.
/// Hold H or L to resize at the macOS keyboard repeat rate.
/// In normal mode, Caps Lock also sends Escape. Caps Lock still toggles.
pub const BINDINGS: [Binding<Mode, Command>; 5] = {
    use Action::{Press, Send, SetMode};
    use Command::{ResizeLeft, ResizeRight};
    use KeyCode::{AnsiH, AnsiL, AnsiR, CapsLock, Escape};
    use Mode::{Normal, Resize};

    [
        Binding::new(Normal, Modifiers::COMMAND, AnsiR, SetMode(Resize)),
        Binding::new(Normal, Modifiers::NONE, CapsLock, Press(Escape)),
        Binding::new(Resize, Modifiers::NONE, AnsiH, Send(ResizeLeft)).repeatable(),
        Binding::new(Resize, Modifiers::NONE, AnsiL, Send(ResizeRight)).repeatable(),
        Binding::new(Resize, Modifiers::NONE, Escape, SetMode(Normal)),
    ]
};

/// Install the default shortcuts on the current thread's run loop.
///
/// # Errors
///
/// Returns the installation error if macOS cannot start the tap.
#[cfg(target_os = "macos")]
pub fn install(
    sender: std::sync::mpsc::Sender<macos_desktop::HotkeyEvent<Command>>,
) -> Result<macos_desktop::HotkeyTap<Command>, macos_desktop::HotkeyTapError> {
    macos_desktop::HotkeyTap::install(BINDINGS, sender)
}
