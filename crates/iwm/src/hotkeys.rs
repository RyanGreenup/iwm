//! Install and run the window manager's keyboard shortcuts.

#[cfg(target_os = "macos")]
use macos_desktop::{HotkeyEvent, HotkeyTap, HotkeyTapError, KeyCode};

#[cfg(target_os = "macos")]
use crate::config::Config;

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

#[cfg(target_os = "macos")]
impl Config<'_> {
    /// Install these shortcuts on the current thread's run loop.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid mappings or if macOS cannot start the tap.
    pub fn install(
        self,
        sender: std::sync::mpsc::Sender<HotkeyEvent<Command>>,
    ) -> Result<HotkeyTap<Command>, HotkeyTapError> {
        HotkeyTap::install_with_remaps(self.bindings.iter().copied(), self.remaps, sender)
    }
}

/// Install the default shortcuts on the current thread's run loop.
///
/// # Errors
///
/// Returns the installation error if macOS cannot start the tap.
#[cfg(target_os = "macos")]
pub fn install(
    sender: std::sync::mpsc::Sender<HotkeyEvent<Command>>,
) -> Result<HotkeyTap<Command>, HotkeyTapError> {
    Config::default().install(sender)
}

/// Install the default shortcuts on a custom keyboard layout.
///
/// # Errors
///
/// Returns an error for invalid mappings or if macOS cannot start the tap.
#[cfg(target_os = "macos")]
pub fn install_with_remaps(
    remaps: &[(KeyCode, KeyCode)],
    sender: std::sync::mpsc::Sender<HotkeyEvent<Command>>,
) -> Result<HotkeyTap<Command>, HotkeyTapError> {
    Config {
        remaps,
        ..Config::default()
    }
    .install(sender)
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
    worker: impl FnOnce(std::sync::mpsc::Receiver<HotkeyEvent<Command>>) -> T + Send,
) -> Result<T, HotkeyTapError> {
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
