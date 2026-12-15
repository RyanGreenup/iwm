use objc2_core_foundation::CFRunLoop;
use std::sync::mpsc;

use crate::HotkeyTapError;

fn run() -> Result<(), HotkeyTapError> {
    let (sender,receiver) = mpsc::channel()
}
