//! Record termination signals so that a run loop can poll for them.

use std::ffi::c_int;
use std::sync::atomic::{AtomicBool, Ordering};

static REQUESTED: AtomicBool = AtomicBool::new(false);

const IGNORE: usize = 1;

unsafe extern "C" {
    fn signal(signum: c_int, handler: usize) -> usize;
}

extern "C" fn record(_: c_int) {
    REQUESTED.store(true, Ordering::Relaxed);
}

/// Record SIGHUP, SIGINT and SIGTERM instead of ending the process.
/// A signal that the parent ignored, such as SIGHUP under `nohup`, stays ignored.
pub fn watch_termination_signals() {
    const HANGUP: c_int = 1;
    const INTERRUPT: c_int = 2;
    const TERMINATE: c_int = 15;
    for number in [HANGUP, INTERRUPT, TERMINATE] {
        // SAFETY: The handler only stores to an atomic, which is async-signal-safe.
        // Both handler values are valid dispositions for these signals.
        unsafe {
            if signal(number, record as extern "C" fn(c_int) as usize) == IGNORE {
                signal(number, IGNORE);
            }
        }
    }
}

/// Whether a watched signal arrived since [`watch_termination_signals`].
pub fn termination_requested() -> bool {
    REQUESTED.load(Ordering::Relaxed)
}
