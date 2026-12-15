//! Install and run the window manager's keyboard shortcuts.

#[cfg(any(target_os = "macos", test))]
use macos_desktop::HotkeyEvent;
#[cfg(target_os = "macos")]
use macos_desktop::{HotkeyTap, HotkeyTapError, KeyCode};

#[cfg(target_os = "macos")]
use crate::{Manager, config::Config};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, schemars::JsonSchema, serde::Serialize)]
pub enum Mode {
    #[default]
    Normal,
    Resize,
    Move,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, schemars::JsonSchema, serde::Serialize)]
pub enum Command {
    ResizeLeft,
    ResizeRight,
    ResizeLeftLarge,
    ResizeRightLarge,
    MoveLeft,
    MoveDown,
    MoveUp,
    MoveRight,
}

#[cfg(target_os = "macos")]
impl Config<'_> {
    /// Install these shortcuts on the current thread's run loop.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid bindings or mappings, or if macOS cannot start the tap.
    pub fn install(
        self,
        sender: std::sync::mpsc::Sender<HotkeyEvent<Command>>,
    ) -> Result<HotkeyTap<Command>, HotkeyTapError> {
        for (index, binding) in self.bindings.iter().enumerate() {
            crate::config::check_binding(binding)
                .map_err(|reason| HotkeyTapError::InvalidBinding { index, reason })?;
        }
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

/// Run the default tap on this thread and execute commands on a worker.
/// Command errors do not stop the worker. Disabling the tap ends the run.
///
/// # Errors
/// Returns an installation error if macOS cannot start the tap.
///
/// # Panics
/// Propagates a panic from the worker.
#[cfg(target_os = "macos")]
pub fn run() -> Result<(), HotkeyTapError> {
    run_with_snapshot_timing(false)
}

/// Run the default hotkeys and optionally log each snapshot duration to stderr.
///
/// # Errors
/// Returns an installation error if macOS cannot start the tap.
///
/// # Panics
/// Propagates a panic from the worker.
#[cfg(target_os = "macos")]
pub fn run_with_snapshot_timing(enabled: bool) -> Result<(), HotkeyTapError> {
    let (sender, receiver) = std::sync::mpsc::channel();
    let tap = install(sender)?;
    let worker = std::thread::spawn(move || {
        let mut manager = Manager::default();
        manager.log_snapshot_timing = enabled;
        process_events(receiver, |command| manager.execute(command));
    });
    tap.run_while(|| !worker.is_finished());
    drop(tap);
    worker
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
    Ok(())
}

#[cfg(any(target_os = "macos", test))]
fn process_events<E: std::fmt::Display>(
    events: impl IntoIterator<Item = HotkeyEvent<Command>>,
    mut execute: impl FnMut(Command) -> Result<(), E>,
) {
    // Finish each animation before taking the next command's snapshot.
    for event in events {
        match event {
            HotkeyEvent::Command(command) => {
                if let Err(error) = execute(command) {
                    eprintln!("{error}");
                }
            }
            HotkeyEvent::TapDisabled => {
                eprintln!("Keyboard tap disabled");
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worker_continues_after_an_error_but_stops_when_disabled() {
        let events = [
            HotkeyEvent::Command(Command::ResizeLeft),
            HotkeyEvent::Command(Command::ResizeRight),
            HotkeyEvent::TapDisabled,
            HotkeyEvent::Command(Command::ResizeLeft),
        ];
        let mut commands = Vec::new();
        process_events(events, |command| {
            commands.push(command);
            Err("window closed")
        });
        assert_eq!(commands, [Command::ResizeLeft, Command::ResizeRight]);
    }

    #[test]
    fn queued_commands_do_not_interrupt_an_animation() {
        use crate::animation::{Animation, Easing};
        use std::time::Duration;

        let animation = Animation {
            duration: Duration::from_millis(1),
            easing: Easing::EaseInOut,
        };
        let events = [
            HotkeyEvent::Command(Command::ResizeRightLarge),
            HotkeyEvent::Command(Command::ResizeLeftLarge),
            HotkeyEvent::TapDisabled,
        ];
        let mut frames = Vec::new();
        process_events(events, |command| {
            animation.animate(|_, progress| frames.push((command, progress)));
            Ok::<_, std::convert::Infallible>(())
        });
        assert_eq!(
            frames,
            [
                (Command::ResizeRightLarge, 0.0),
                (Command::ResizeRightLarge, 1.0),
                (Command::ResizeLeftLarge, 0.0),
                (Command::ResizeLeftLarge, 1.0),
            ]
        );
    }
}
