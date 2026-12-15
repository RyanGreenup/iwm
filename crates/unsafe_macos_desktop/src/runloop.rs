use objc2_core_foundation::{CFRunLoop, CFRunLoopRunResult, kCFRunLoopDefaultMode};

use crate::HotkeyTap;

impl<C: Copy + 'static> HotkeyTap<C> {
    /// Run on the installing thread until disabled, stopped, or the worker exits.
    pub fn run_while(&self, mut running: impl FnMut() -> bool) {
        // SAFETY: Core Foundation owns the immutable default mode string.
        let mode = unsafe { kCFRunLoopDefaultMode };
        while self.is_enabled() && running() {
            let result = CFRunLoop::run_in_mode(mode, 0.25, true);
            if matches!(
                result,
                CFRunLoopRunResult::Finished | CFRunLoopRunResult::Stopped
            ) {
                break;
            }
        }
    }
}
