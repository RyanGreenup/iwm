//! macOS virtual keycodes from `HIToolbox/Events.h` (macOS 26.5 SDK).
//!
//! `Ansi*` names describe positions on a US keyboard, not the characters
//! produced by the active layout. These are macOS codes, not USB HID usages.

// The tap indexes held keys by virtual keycode.
pub(crate) const KEY_SLOTS: usize = 128;

macro_rules! keycodes {
    ($($(#[$attr:meta])* $key:ident = $code:literal,)*) => {
        /// A physical key recognized by the macOS SDK.
        #[derive(Clone, Copy, Debug, Eq, PartialEq, schemars::JsonSchema, serde::Serialize)]
        #[repr(u16)]
        pub enum KeyCode {
            $($(#[$attr])* $key = $code,)*
        }

        const _: () = { $(assert!($code < KEY_SLOTS);)* };

        impl KeyCode {
            /// Short name for a shortcut, such as `H` or `Escape`.
            pub fn name(self) -> &'static str {
                let name = match self {
                    $(Self::$key => stringify!($key),)*
                };
                name.strip_prefix("Ansi").unwrap_or(name)
            }

            /// Match a shortcut name without regard to ASCII case.
            pub fn from_name(name: &str) -> Option<Self> {
                const KEYS: &[KeyCode] = &[$(KeyCode::$key),*];
                KEYS.iter().copied().find(|key| key.name().eq_ignore_ascii_case(name))
            }

            /// Return the macOS virtual keycode.
            #[must_use]
            pub const fn raw(self) -> u16 {
                self as u16
            }

            /// Return `None` if the SDK does not name this code.
            #[must_use]
            pub const fn from_raw(code: u16) -> Option<Self> {
                match code {
                    $($code => Some(Self::$key),)*
                    _ => None,
                }
            }
        }
    };
}

keycodes! {
    // ANSI letters
    AnsiA = 0x00,
    AnsiB = 0x0B,
    AnsiC = 0x08,
    AnsiD = 0x02,
    AnsiE = 0x0E,
    AnsiF = 0x03,
    AnsiG = 0x05,
    AnsiH = 0x04,
    AnsiI = 0x22,
    AnsiJ = 0x26,
    AnsiK = 0x28,
    AnsiL = 0x25,
    AnsiM = 0x2E,
    AnsiN = 0x2D,
    AnsiO = 0x1F,
    AnsiP = 0x23,
    AnsiQ = 0x0C,
    AnsiR = 0x0F,
    AnsiS = 0x01,
    AnsiT = 0x11,
    AnsiU = 0x20,
    AnsiV = 0x09,
    AnsiW = 0x0D,
    AnsiX = 0x07,
    AnsiY = 0x10,
    AnsiZ = 0x06,

    // ANSI number row and punctuation
    Ansi0 = 0x1D,
    Ansi1 = 0x12,
    Ansi2 = 0x13,
    Ansi3 = 0x14,
    Ansi4 = 0x15,
    Ansi5 = 0x17,
    Ansi6 = 0x16,
    Ansi7 = 0x1A,
    Ansi8 = 0x1C,
    Ansi9 = 0x19,
    AnsiGrave = 0x32,
    AnsiMinus = 0x1B,
    AnsiEqual = 0x18,
    AnsiLeftBracket = 0x21,
    AnsiRightBracket = 0x1E,
    AnsiBackslash = 0x2A,
    AnsiSemicolon = 0x29,
    AnsiQuote = 0x27,
    AnsiComma = 0x2B,
    AnsiPeriod = 0x2F,
    AnsiSlash = 0x2C,

    // ANSI numeric keypad
    AnsiKeypad0 = 0x52,
    AnsiKeypad1 = 0x53,
    AnsiKeypad2 = 0x54,
    AnsiKeypad3 = 0x55,
    AnsiKeypad4 = 0x56,
    AnsiKeypad5 = 0x57,
    AnsiKeypad6 = 0x58,
    AnsiKeypad7 = 0x59,
    AnsiKeypad8 = 0x5B,
    AnsiKeypad9 = 0x5C,
    AnsiKeypadClear = 0x47,
    AnsiKeypadDecimal = 0x41,
    AnsiKeypadDivide = 0x4B,
    AnsiKeypadEnter = 0x4C,
    AnsiKeypadEquals = 0x51,
    AnsiKeypadMinus = 0x4E,
    AnsiKeypadMultiply = 0x43,
    AnsiKeypadPlus = 0x45,

    // Editing and navigation
    Return = 0x24,
    Tab = 0x30,
    Space = 0x31,
    /// Backspace on an Apple keyboard.
    Delete = 0x33,
    Escape = 0x35,
    ContextualMenu = 0x6E,
    Help = 0x72,
    Home = 0x73,
    End = 0x77,
    PageUp = 0x74,
    PageDown = 0x79,
    ForwardDelete = 0x75,
    LeftArrow = 0x7B,
    RightArrow = 0x7C,
    DownArrow = 0x7D,
    UpArrow = 0x7E,

    // Modifiers (unprefixed variants denote the left-hand key)
    Command = 0x37,
    RightCommand = 0x36,
    Shift = 0x38,
    RightShift = 0x3C,
    Option = 0x3A,
    RightOption = 0x3D,
    Control = 0x3B,
    RightControl = 0x3E,
    CapsLock = 0x39,
    Function = 0x3F,

    // Function and audio keys
    F1 = 0x7A,
    F2 = 0x78,
    F3 = 0x63,
    F4 = 0x76,
    F5 = 0x60,
    F6 = 0x61,
    F7 = 0x62,
    F8 = 0x64,
    F9 = 0x65,
    F10 = 0x6D,
    F11 = 0x67,
    F12 = 0x6F,
    F13 = 0x69,
    F14 = 0x6B,
    F15 = 0x71,
    F16 = 0x6A,
    F17 = 0x40,
    F18 = 0x4F,
    F19 = 0x50,
    F20 = 0x5A,
    VolumeUp = 0x48,
    VolumeDown = 0x49,
    Mute = 0x4A,

    // ISO- and JIS-specific keys
    IsoSection = 0x0A,
    JisYen = 0x5D,
    JisUnderscore = 0x5E,
    JisKeypadComma = 0x5F,
    JisEisu = 0x66,
    JisKana = 0x68,
}
