//! Install and run the window manager's keyboard shortcuts.

#[cfg(any(target_os = "macos", test))]
use macos_desktop::HotkeyEvent;
#[cfg(target_os = "macos")]
use macos_desktop::{HotkeyTap, HotkeyTapError, KeyCode, WindowError};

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
    /// Focus the next window in the tiling order. Wraps around.
    FocusNext,
    FocusPrevious,
    /// Exchange the focused window with the next tiled window.
    SwapNext,
    SwapPrevious,
    /// Make the focused window the first tile. If it is the first tile, promote the second.
    Zoom,
    /// Give the first tile 5% more of the display.
    GrowMaster,
    ShrinkMaster,
    /// Switch between the spiral and one full-size window at a time.
    ToggleMonocle,
    /// Tile the focused window or let it keep its own frame.
    ToggleFloating,
    /// Press the close button of the focused window.
    Close,
    /// Show only the windows with this tag, from 1 to 9.
    View(u8),
    /// Add this tag to the view or remove it.
    ToggleView(u8),
    ViewAll,
    /// Return to the view before the last change.
    ViewPrevious,
    /// Give the focused window this tag only.
    Tag(u8),
    /// Add this tag to the focused window or remove it.
    ToggleTag(u8),
    TagAll,
    /// Restore the hidden windows and stop iwm.
    Quit,
}

impl Command {
    /// The tag number of a tag command.
    pub const fn tag(self) -> Option<u8> {
        match self {
            Self::View(tag) | Self::ToggleView(tag) | Self::Tag(tag) | Self::ToggleTag(tag) => {
                Some(tag)
            }
            _ => None,
        }
    }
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

/// Run the window manager and optionally log snapshot durations and state to stderr.
///
/// The manager tiles the windows in view, hides the others and then follows the
/// shortcuts. A timer notices windows that open or close. SIGINT, SIGTERM, SIGHUP
/// and the quit shortcut restore the hidden windows before the function returns.
///
/// # Errors
/// Returns an installation error if macOS cannot start the tap.
///
/// # Panics
/// Propagates a panic from the worker.
#[cfg(target_os = "macos")]
pub fn run_with_snapshot_timing(enabled: bool) -> Result<(), HotkeyTapError> {
    use std::sync::mpsc::RecvTimeoutError;

    use crate::Flow;

    let (sender, receiver) = std::sync::mpsc::channel();
    let quit = sender.clone();
    let tap = install(sender)?;
    macos_desktop::watch_termination_signals();
    let worker = std::thread::spawn(move || {
        #[expect(
            clippy::field_reassign_with_default,
            reason = "the other fields are private to the manager"
        )]
        let mut manager = {
            let mut manager = Manager::default();
            manager.log_snapshot_timing = enabled;
            manager
        };
        let report = |manager: &Manager, what: &str, result: Result<(), WindowError>| {
            if let Err(error) = result {
                eprintln!("iwm {what}: {error}");
            }
            if enabled {
                eprintln!("iwm {what} {}", manager.status());
            }
        };
        let mut secure_input = None;
        report_secure_input(&mut secure_input);
        let started = manager.start();
        report(&manager, "start", started);
        process_events(
            |wait| match receiver.recv_timeout(wait) {
                Ok(event) => Input::Event(event),
                Err(RecvTimeoutError::Timeout) => Input::Idle,
                Err(RecvTimeoutError::Disconnected) => Input::Closed,
            },
            |command| {
                let Some(command) = command else {
                    report_secure_input(&mut secure_input);
                    let before = manager.status();
                    let result = manager.tick();
                    if result.is_err() || (enabled && before != manager.status()) {
                        report(&manager, "tick", result);
                    }
                    return Flow::Continue;
                };
                let result = manager.handle(command);
                let flow = *result.as_ref().unwrap_or(&Flow::Continue);
                report(&manager, &format!("{command:?}"), result.map(|_| ()));
                flow
            },
        );
        let released = manager.release();
        report(&manager, "quit", released);
    });
    tap.run_while(|| !worker.is_finished() && !macos_desktop::termination_requested());
    // The worker needs the main run loop for display queries until it has stopped.
    let _ = quit.send(HotkeyEvent::Command(Command::Quit));
    while !worker.is_finished() {
        tap.run_once();
    }
    drop(tap);
    worker
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
    Ok(())
}

/// Say on stderr when secure keyboard entry starts or stops, because the tap
/// receives no key presses meanwhile (Apple TN2150). `known` is the last holder reported.
#[cfg(target_os = "macos")]
fn report_secure_input(known: &mut Option<i32>) {
    let holder = macos_desktop::secure_input_pid();
    if std::mem::replace(known, holder) == holder {
        return;
    }
    match holder {
        Some(pid) => eprintln!(
            "iwm: warning: process {pid} turned on secure keyboard entry. macOS hides key \
             presses from iwm until it turns that off. A focused password field does \
             this, and so does Terminal > Secure Keyboard Entry."
        ),
        None => eprintln!("iwm: secure keyboard entry is off, shortcuts work again"),
    }
}

#[cfg(any(target_os = "macos", test))]
enum Input {
    Event(HotkeyEvent<Command>),
    /// No event arrived within the wait.
    Idle,
    Closed,
}

/// Run each command to completion, so that an animation ends before the next snapshot.
/// Call `handle(None)` when the desktop may have changed without a command:
/// soon after each command, then once per second.
#[cfg(any(target_os = "macos", test))]
fn process_events(
    mut next: impl FnMut(std::time::Duration) -> Input,
    mut handle: impl FnMut(Option<Command>) -> crate::Flow,
) {
    use std::time::Duration;

    const SETTLE: Duration = Duration::from_millis(200);
    const POLL: Duration = Duration::from_secs(1);
    let mut wait = POLL;
    loop {
        match next(wait) {
            Input::Event(HotkeyEvent::Command(command)) => {
                if handle(Some(command)) == crate::Flow::Quit {
                    break;
                }
                wait = SETTLE;
            }
            Input::Event(HotkeyEvent::TapDisabled) => {
                eprintln!("Keyboard tap disabled");
                break;
            }
            Input::Idle => {
                handle(None);
                wait = POLL;
            }
            Input::Closed => break,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Flow;

    fn replay(events: &[HotkeyEvent<Command>]) -> impl FnMut(std::time::Duration) -> Input + '_ {
        let mut events = events.iter().copied();
        move |_| events.next().map_or(Input::Idle, Input::Event)
    }

    #[test]
    fn worker_stops_at_quit_or_when_the_tap_is_disabled() {
        let quit = [
            HotkeyEvent::Command(Command::FocusNext),
            HotkeyEvent::Command(Command::Quit),
            HotkeyEvent::Command(Command::FocusPrevious),
        ];
        let disabled = [
            HotkeyEvent::Command(Command::ResizeLeft),
            HotkeyEvent::TapDisabled,
            HotkeyEvent::Command(Command::ResizeRight),
        ];
        for (events, expected) in [
            (&quit[..], vec![Command::FocusNext, Command::Quit]),
            (&disabled[..], vec![Command::ResizeLeft]),
        ] {
            let mut commands = Vec::new();
            process_events(replay(events), |command| {
                commands.extend(command);
                if command == Some(Command::Quit) {
                    Flow::Quit
                } else {
                    Flow::Continue
                }
            });
            assert_eq!(commands, expected);
        }
    }

    #[test]
    fn worker_checks_the_desktop_soon_after_a_command_and_then_every_second() {
        let mut inputs = vec![
            Input::Closed,
            Input::Idle,
            Input::Idle,
            Input::Event(HotkeyEvent::Command(Command::Zoom)),
            Input::Idle,
        ];
        let mut waits = Vec::new();
        let mut handled = Vec::new();
        process_events(
            |wait| {
                waits.push(wait.as_millis());
                inputs.pop().unwrap()
            },
            |command| {
                handled.push(command);
                Flow::Continue
            },
        );
        assert_eq!(waits, [1000, 1000, 200, 1000, 1000]);
        assert_eq!(handled, [None, Some(Command::Zoom), None, None]);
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
        process_events(replay(&events), |command| {
            animation.animate(|_, progress| frames.push((command.unwrap(), progress)));
            Flow::Continue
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
