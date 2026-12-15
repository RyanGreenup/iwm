//! Keyboard shortcuts and optional physical key remaps.
//!
//! ```
//! use iwm::config::Config;
//! use garde::Validate;
//!
//! Config::default().validate().unwrap();
//!
//! let schema = iwm::config::schema();
//! let pair = &schema.as_value()["properties"]["remaps"]["items"];
//! assert_eq!(pair["minItems"], 2);
//! assert_eq!(pair["maxItems"], 2);
//! ```

use macos_desktop::{Action, Binding, KeyCode, Modifiers};

use crate::hotkeys::{Command, Mode};

#[derive(Clone, Copy, Debug, garde::Validate, schemars::JsonSchema, serde::Serialize)]
pub struct Config<'a> {
    /// The first matching binding wins.
    #[garde(inner(custom(|binding, &()| check_binding(binding).map_err(garde::Error::new))))]
    pub bindings: &'a [Binding<Mode, Command>],
    /// Physical-to-logical key pairs applied before shortcut matching.
    #[schemars(default)]
    #[garde(custom(|remaps, &()| check_remaps(remaps)))]
    pub remaps: &'a [(KeyCode, KeyCode)],
}

/// Generate the JSON Schema for [`Config`].
pub fn schema() -> schemars::Schema {
    schemars::schema_for!(Config<'_>)
}

pub(crate) fn check_binding(binding: &Binding<Mode, Command>) -> Result<(), &'static str> {
    if binding.key.is_modifier() {
        return Err("put modifier keys in modifiers, not key");
    }
    if !Modifiers::all().contains(binding.modifiers) {
        return Err("unknown modifier flags");
    }
    if binding.repeat
        && (binding.key == KeyCode::CapsLock || matches!(binding.action, Action::SetMode(_)))
    {
        return Err("Caps Lock and mode switches cannot repeat");
    }
    Ok(())
}

fn check_remaps(remaps: &[(KeyCode, KeyCode)]) -> garde::Result {
    macos_desktop::validate_remaps(remaps).map_err(|key| {
        garde::Error::new(format!(
            "duplicate source or incompatible target for {key:?}"
        ))
    })
}

impl Default for Config<'_> {
    fn default() -> Self {
        Self {
            bindings: BINDINGS,
            remaps: &[],
        }
    }
}

/// In resize mode, hold H or L for 20-point steps. Add Shift for one animated step
/// of 25% of the current width (at least 40 points).
/// Control+Option+M enters move mode. H, J, K and L move left, down, up and right.
/// In normal mode, hold Control+Option with the same keys for a single move.
pub const BINDINGS: &[Binding<Mode, Command>] = {
    use Action::{Press, Send, SetMode};
    use Command::{
        MoveDown, MoveLeft, MoveRight, MoveUp, ResizeLeft, ResizeLeftLarge, ResizeRight,
        ResizeRightLarge,
    };
    use KeyCode::{
        AnsiH as H, AnsiJ as J, AnsiK as K, AnsiL as L, AnsiM as M, AnsiR as R, CapsLock, Escape,
    };
    use Mode::{Move, Normal, Resize};

    let wm = Modifiers::COMMAND;
    let control_option = Modifiers::CONTROL.union(Modifiers::OPTION);
    let none = Modifiers::NONE;

    &[
        Binding::new(Normal, wm, R, SetMode(Resize)),
        Binding::new(Normal, none, CapsLock, Press(Escape)),
        Binding::new(Normal, control_option, M, SetMode(Move)),
        Binding::new(Normal, control_option, H, Send(MoveLeft)),
        Binding::new(Normal, control_option, J, Send(MoveDown)),
        Binding::new(Normal, control_option, K, Send(MoveUp)),
        Binding::new(Normal, control_option, L, Send(MoveRight)),
        Binding::new(Move, none, H, Send(MoveLeft)),
        Binding::new(Move, none, J, Send(MoveDown)),
        Binding::new(Move, none, K, Send(MoveUp)),
        Binding::new(Move, none, L, Send(MoveRight)),
        Binding::new(Move, none, Escape, SetMode(Normal)),
        Binding::new(Resize, none, H, Send(ResizeLeft)).repeatable(),
        Binding::new(Resize, none, L, Send(ResizeRight)).repeatable(),
        Binding::new(Resize, Modifiers::SHIFT, H, Send(ResizeLeftLarge)),
        Binding::new(Resize, Modifiers::SHIFT, L, Send(ResizeRightLarge)),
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

#[cfg(test)]
mod tests {
    use garde::Validate;

    use super::*;
    use KeyCode::{AnsiH, AnsiL, CapsLock, Option, Shift};

    #[test]
    fn accepts_modifier_swaps_and_empty_shortcuts() {
        Config {
            bindings: &[],
            remaps: PC_LAYOUT,
        }
        .validate()
        .unwrap();
    }

    #[test]
    fn rejects_duplicate_sources_and_cross_type_remaps() {
        for remaps in [
            &[(AnsiH, AnsiL), (AnsiH, AnsiH)][..],
            &[(Option, AnsiL)],
            &[(AnsiH, CapsLock)],
        ] {
            let config = Config {
                remaps,
                ..Config::default()
            };
            assert!(config.validate().is_err(), "{remaps:?}");
        }
    }

    #[test]
    fn reports_each_unusable_binding_by_index() {
        let send = Action::Send(Command::ResizeLeft);
        let bindings = [
            Binding::new(Mode::Normal, Modifiers::NONE, Shift, send),
            Binding::new(Mode::Normal, Modifiers::NONE, CapsLock, send).repeatable(),
            Binding::new(
                Mode::Normal,
                Modifiers::NONE,
                AnsiL,
                Action::SetMode(Mode::Resize),
            )
            .repeatable(),
            Binding::new(Mode::Normal, Modifiers::from_bits_retain(128), AnsiH, send),
        ];
        let errors = Config {
            bindings: &bindings,
            remaps: &[],
        }
        .validate()
        .unwrap_err();
        let paths: Vec<_> = errors.iter().map(|(path, _)| path.to_string()).collect();
        assert_eq!(
            paths,
            ["bindings[0]", "bindings[1]", "bindings[2]", "bindings[3]"]
        );
    }
}
