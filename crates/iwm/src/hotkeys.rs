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

/// PC layout: Control, Super (Command), Alt (Option), Space. Globe stays in place.
/// Pass this to `install_with_remaps` instead of changing system preferences.
pub const PC_LAYOUT: [(KeyCode, KeyCode); 4] = [
    (KeyCode::Option, KeyCode::Command),
    (KeyCode::Command, KeyCode::Option),
    (KeyCode::RightOption, KeyCode::RightCommand),
    (KeyCode::RightCommand, KeyCode::RightOption),
];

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

/// Install the default shortcuts on a custom keyboard layout.
///
/// # Errors
///
/// Returns an error for invalid mappings or if macOS cannot start the tap.
#[cfg(target_os = "macos")]
pub fn install_with_remaps(
    remaps: &[(KeyCode, KeyCode)],
    sender: std::sync::mpsc::Sender<macos_desktop::HotkeyEvent<Command>>,
) -> Result<macos_desktop::HotkeyTap<Command>, macos_desktop::HotkeyTapError> {
    macos_desktop::HotkeyTap::install_with_remaps(BINDINGS, remaps, sender)
}

/// Drive the default tap on this thread. The worker can own a desktop and a
/// manager without blocking keyboard delivery during Accessibility requests.
/// Returning from the worker stops the tap. Disabling the tap closes the channel.
///
/// # Errors
/// Returns an installation error if macOS cannot start the tap.
///
/// # Panics
/// Propagates a panic from the worker.
#[cfg(target_os = "macos")]
pub fn run<T: Send>(
    worker: impl FnOnce(std::sync::mpsc::Receiver<macos_desktop::HotkeyEvent<Command>>) -> T + Send,
) -> Result<T, macos_desktop::HotkeyTapError> {
    let (sender, receiver) = std::sync::mpsc::channel();
    let tap = install(sender)?;
    Ok(std::thread::scope(|scope| {
        let thread = scope.spawn(move || worker(receiver));
        tap.run_while(|| !thread.is_finished());
        drop(tap);
        thread
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    }))
}
