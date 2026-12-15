//! Keyboard shortcuts and optional physical key remaps.
//!
//! ```
//! use iwm::config::Config;
//!
//! let schema = schemars::schema_for!(Config<'_>);
//! let pair = &schema.as_value()["properties"]["remaps"]["items"];
//! assert_eq!(pair["minItems"], 2);
//! assert_eq!(pair["maxItems"], 2);
//! ```

use macos_desktop::{Action, Binding, KeyCode, Modifiers};

use crate::hotkeys::{Command, Mode};

#[derive(Clone, Copy, Debug, schemars::JsonSchema)]
pub struct Config<'a> {
    /// The first matching binding wins.
    pub bindings: &'a [Binding<Mode, Command>],
    /// Physical-to-logical key pairs applied before shortcut matching.
    #[schemars(default)]
    pub remaps: &'a [(KeyCode, KeyCode)],
}

impl Default for Config<'_> {
    fn default() -> Self {
        Self {
            bindings: BINDINGS,
            remaps: &[],
        }
    }
}

/// Command+R enters resize mode. Escape returns to normal mode.
/// Hold H or L to resize at the macOS keyboard repeat rate.
/// In normal mode, Caps Lock also sends Escape. Caps Lock still toggles.
pub const BINDINGS: &[Binding<Mode, Command>] = {
    use Action::{Press, Send, SetMode};
    use Command::{ResizeLeft, ResizeRight};
    use KeyCode::{AnsiH as H, AnsiL as L, AnsiR as R, CapsLock, Escape};
    use Mode::{Normal, Resize};

    let wm = Modifiers::COMMAND;
    let none = Modifiers::NONE;

    &[
        Binding::new(Normal, wm, R, SetMode(Resize)),
        Binding::new(Normal, none, CapsLock, Press(Escape)),
        Binding::new(Resize, none, H, Send(ResizeLeft)).repeatable(),
        Binding::new(Resize, none, L, Send(ResizeRight)).repeatable(),
        Binding::new(Resize, none, Escape, SetMode(Normal)),
    ]
};

/// PC layout: Control, Super (Command), Alt (Option), Space. Globe stays in place.
/// Set [`Config::remaps`] to this slice to swap Command and Option on both sides.
pub const PC_LAYOUT: &[(KeyCode, KeyCode)] = &[
    (KeyCode::Option, KeyCode::Command),
    (KeyCode::Command, KeyCode::Option),
    (KeyCode::RightOption, KeyCode::RightCommand),
    (KeyCode::RightCommand, KeyCode::RightOption),
];
