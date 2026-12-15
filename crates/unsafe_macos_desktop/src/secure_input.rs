//! Secure keyboard entry, which hides key presses from event taps (Apple TN2150).

use objc2_core_foundation::{CFNumber, CFString, CFType};
use objc2_core_graphics::CGSessionCopyCurrentDictionary;

/// The process that holds secure keyboard entry, for example for a password
/// field or Terminal's Secure Keyboard Entry. A keyboard tap receives no key
/// presses until that process releases it. `None` if secure entry is off.
pub fn secure_input_pid() -> Option<i32> {
    // The session dictionary carries this key only while secure entry is on.
    let session = CGSessionCopyCurrentDictionary()?;
    // SAFETY: The session dictionary has CFString keys and CF objects for values.
    let values = unsafe { session.cast_unchecked::<CFString, CFType>() };
    values
        .get(&CFString::from_static_str("kCGSSessionSecureInputPID"))?
        .downcast::<CFNumber>()
        .ok()?
        .as_i32()
}
