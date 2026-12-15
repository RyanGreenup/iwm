//! Public macOS desktop APIs and owned snapshots of other applications' windows.

#[cfg(target_os = "macos")]
mod accessibility;
#[cfg(target_os = "macos")]
mod application;
mod hotkey;
#[path = "hotkeys/keycode_map.rs"]
mod keycode_map;
#[cfg(target_os = "macos")]
mod quartz;
#[cfg(any(target_os = "macos", test))]
#[path = "hotkeys/remap.rs"]
mod remap;
#[cfg(target_os = "macos")]
mod runloop;
mod window;

#[cfg(target_os = "macos")]
pub use accessibility::WindowInterface;
#[cfg(target_os = "macos")]
pub use application::{Desktop, WindowAction, WindowError};

pub use hotkey::{Action, Binding, HotkeyEvent, Modifiers};
#[cfg(target_os = "macos")]
pub use hotkey::{HotkeyTap, HotkeyTapError};
pub use keycode_map::KeyCode;
#[cfg(target_os = "macos")]
pub use quartz::{cursor_position, quartz_windows};
pub use window::{Application, QuartzWindow, Rect, Snapshot, Window, WindowCapabilities, WindowId};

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
