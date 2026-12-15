//! Public macOS desktop APIs and owned snapshots of other applications' windows.

#[cfg(target_os = "macos")]
mod accessibility;
#[cfg(target_os = "macos")]
mod application;
mod cursor;
mod hotkey;
#[path = "hotkeys/keycode_map.rs"]
mod keycode_map;
#[cfg(any(target_os = "macos", test))]
mod pulse;
#[cfg(target_os = "macos")]
mod quartz;
#[path = "hotkeys/remap.rs"]
mod remap;
#[cfg(target_os = "macos")]
mod runloop;
#[cfg(any(target_os = "macos", test))]
mod screen;
#[cfg(target_os = "macos")]
mod secure_input;
#[cfg(target_os = "macos")]
mod signal;
mod window;

#[cfg(target_os = "macos")]
pub use accessibility::{WindowInterface, request_accessibility};
#[cfg(target_os = "macos")]
pub use application::{Desktop, WindowError};
pub use cursor::Cursor;
#[cfg(target_os = "macos")]
pub use cursor::CursorError;
pub use hotkey::{Action, Binding, HotkeyEvent, Modifiers};
#[cfg(target_os = "macos")]
pub use hotkey::{HotkeyTap, HotkeyTapError};
pub use keycode_map::KeyCode;
#[cfg(target_os = "macos")]
pub use quartz::quartz_windows;
pub use remap::validate_remaps;
#[cfg(target_os = "macos")]
pub use secure_input::secure_input_pid;
#[cfg(target_os = "macos")]
pub use signal::{termination_requested, watch_termination_signals};
pub use window::{
    Application, FocusKind, FocusPulse, QuartzWindow, Rect, Snapshot, Window, WindowAction,
    WindowCapabilities, WindowId,
};

pub fn add(left: u64, right: u64) -> u64 {
    left + right
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_works() {
        let result = add(2, 2);
        assert_eq!(result, 4);
    }
}
