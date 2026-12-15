// Placeholder uses of the macOS bindings this crate is scaffolded around, so the
// workspace check that every declared dependency is named in the code passes.
// Drop each line once a module (accessibility, hotkey, observer, ...) uses the
// crate for real.
#[cfg(target_os = "macos")]
mod planned_dependencies {
    use objc2 as _;
    use objc2_app_kit as _;
    use objc2_foundation as _;
}

mod hotkey;
#[path = "hotkeys/keycode_map.rs"]
mod keycode_map;
#[cfg(any(target_os = "macos", test))]
#[path = "hotkeys/remap.rs"]
mod remap;
mod runloop;

pub use hotkey::{Action, Binding, HotkeyEvent, Modifiers};
#[cfg(target_os = "macos")]
pub use hotkey::{HotkeyTap, HotkeyTapError};
pub use keycode_map::KeyCode;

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
