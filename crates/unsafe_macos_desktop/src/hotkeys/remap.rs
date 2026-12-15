use crate::KeyCode;
use crate::keycode_map::KEY_SLOTS;

// IOKit/hidsystem/IOLLEvent.h: NX_*MASK and NX_DEVICE*KEYMASK.
// Quartz reports both the modifier family and the physical side of the key.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(
    not(any(target_os = "macos", test)),
    expect(dead_code, reason = "Only Quartz needs the physical side flags")
)]
struct Modifier {
    key: KeyCode,
    family: u64,
    side: u64,
    right_side: u64,
}

const fn pair(family: u64, left: (KeyCode, u64), right: (KeyCode, u64)) -> [Modifier; 2] {
    [
        Modifier {
            key: left.0,
            family,
            side: left.1,
            right_side: right.1,
        },
        Modifier {
            key: right.0,
            family,
            side: right.1,
            right_side: right.1,
        },
    ]
}

const MODIFIERS: [Modifier; 9] = {
    use KeyCode::{Command, Control, Function, Option, RightCommand, RightControl, RightOption};
    use KeyCode::{RightShift, Shift};

    let [ls, rs] = pair(0x0002_0000, (Shift, 0x02), (RightShift, 0x04));
    let [lc, rc] = pair(0x0004_0000, (Control, 0x01), (RightControl, 0x2000));
    let [lo, ro] = pair(0x0008_0000, (Option, 0x20), (RightOption, 0x40));
    let [lm, rm] = pair(0x0010_0000, (Command, 0x08), (RightCommand, 0x10));
    let function = Modifier {
        key: Function,
        family: 0x0080_0000,
        side: 0,
        right_side: 0,
    };
    [ls, rs, lc, rc, lo, ro, lm, rm, function]
};

fn modifier(key: KeyCode) -> Option<Modifier> {
    MODIFIERS.into_iter().find(|entry| entry.key == key)
}

impl KeyCode {
    /// Modifier keys change flags instead of sending ordinary key presses.
    /// The tap handles Caps Lock separately.
    pub fn is_modifier(self) -> bool {
        modifier(self).is_some()
    }
}

/// Check physical key mappings without installing a keyboard tap.
///
/// # Errors
/// Returns the first duplicate source or source with an incompatible target.
pub fn validate_remaps(remaps: &[(KeyCode, KeyCode)]) -> Result<(), KeyCode> {
    remap_targets(remaps).map(|_| ())
}

fn remap_targets(
    remaps: &[(KeyCode, KeyCode)],
) -> Result<([Option<KeyCode>; KEY_SLOTS], u64), KeyCode> {
    let mut keys = [None; KEY_SLOTS];
    let mut families = 0;
    for &(source, target) in remaps {
        if keys[usize::from(source.raw())].replace(target).is_some() {
            return Err(source);
        }
        if source == target {
            continue;
        }
        match (modifier(source), modifier(target)) {
            (Some(from), Some(_)) => families |= from.family,
            (None, None) if source != KeyCode::CapsLock && target != KeyCode::CapsLock => {}
            _ => return Err(source),
        }
    }
    Ok((keys, families))
}

#[cfg(any(target_os = "macos", test))]
#[derive(Debug)]
pub(crate) struct KeyMap {
    keys: [Option<KeyCode>; KEY_SLOTS],
    modifiers: Vec<(Modifier, Modifier)>,
}

#[cfg(any(target_os = "macos", test))]
impl KeyMap {
    // Compile once. Each source maps directly to its destination, never through another rule.
    pub(crate) fn new(remaps: &[(KeyCode, KeyCode)]) -> Result<Self, KeyCode> {
        let (keys, families) = remap_targets(remaps)?;
        // Include an unchanged sibling so it can keep the original family flag set.
        let mut modifiers = Vec::new();
        for from in MODIFIERS {
            if families & from.family != 0 {
                let target = keys[usize::from(from.key.raw())].unwrap_or(from.key);
                modifiers.push((from, modifier(target).ok_or(from.key)?));
            }
        }
        Ok(Self { keys, modifiers })
    }

    pub(crate) fn key(&self, physical: KeyCode) -> KeyCode {
        self.keys[usize::from(physical.raw())].unwrap_or(physical)
    }

    pub(crate) fn flags(&self, flags: u64) -> u64 {
        let mut remove = 0;
        let mut add = 0;
        for (from, to) in &self.modifiers {
            if flags & from.family == 0 {
                continue;
            }
            remove |= from.family | from.side;
            if from.side == 0 || flags & from.side != 0 {
                // Fn has no side bits, but its target can have one.
                add |= to.family | to.side;
            } else if from.side != from.right_side && flags & from.right_side == 0 {
                // With neither side present, use the left mapping without inventing a side.
                add |= to.family;
            }
        }
        (flags & !remove) | add
    }
}

#[cfg(test)]
mod tests {
    use super::KeyMap;
    use crate::KeyCode::{
        AnsiA, AnsiB, CapsLock, Command, Control, Function, Option, RightCommand, RightOption,
    };

    const LEFT_OPTION: u64 = 0x0008_0020;
    const RIGHT_OPTION: u64 = 0x0008_0040;
    const LEFT_COMMAND: u64 = 0x0010_0008;
    const RIGHT_COMMAND: u64 = 0x0010_0010;
    const LEFT_CONTROL: u64 = 0x0004_0001;
    const FN: u64 = 0x0080_0000;

    #[test]
    fn swaps_use_the_original_flags_and_preserve_other_keys() {
        let map = KeyMap::new(&[(Option, Command), (Command, Option)]).unwrap();
        let other = LEFT_CONTROL | FN | 0x0001_0100;
        assert_eq!(map.key(Option), Command);
        assert_eq!(map.key(Command), Option);
        assert_eq!(map.key(RightOption), RightOption);
        assert_eq!(map.flags(LEFT_OPTION | other), LEFT_COMMAND | other);
        assert_eq!(map.flags(LEFT_COMMAND), LEFT_OPTION);
        assert_eq!(
            map.flags(LEFT_COMMAND | LEFT_OPTION),
            LEFT_COMMAND | LEFT_OPTION
        );
        assert_eq!(
            map.flags(LEFT_OPTION | RIGHT_OPTION),
            LEFT_COMMAND | RIGHT_OPTION
        );
        assert_eq!(map.flags(RIGHT_OPTION), RIGHT_OPTION);
        assert_eq!(map.flags(0), 0);
    }

    #[test]
    fn pc_layout_swaps_both_sides_and_keeps_control_and_globe() {
        let map = KeyMap::new(&[
            (Option, Command),
            (Command, Option),
            (RightOption, RightCommand),
            (RightCommand, RightOption),
        ])
        .unwrap();
        assert_eq!(map.key(Control), Control);
        assert_eq!(map.key(Function), Function);
        assert_eq!(map.key(RightCommand), RightOption);
        assert_eq!(map.key(RightOption), RightCommand);
        assert_eq!(map.flags(LEFT_CONTROL | FN), LEFT_CONTROL | FN);
        assert_eq!(map.flags(LEFT_OPTION), LEFT_COMMAND);
        assert_eq!(map.flags(LEFT_COMMAND), LEFT_OPTION);
        assert_eq!(map.flags(RIGHT_COMMAND), RIGHT_OPTION);
        assert_eq!(map.flags(RIGHT_OPTION), RIGHT_COMMAND);
        assert_eq!(
            map.flags(LEFT_COMMAND | RIGHT_OPTION),
            LEFT_OPTION | RIGHT_COMMAND
        );
        assert_eq!(map.flags(0x0008_0000), 0x0010_0000);
        assert_eq!(map.flags(0x0010_0000), 0x0008_0000);
    }

    #[test]
    fn generic_flags_and_globe_do_not_require_side_bits() {
        let map = KeyMap::new(&[(Control, Function), (Function, Control)]).unwrap();
        assert_eq!(map.flags(0x0004_0000), FN);
        assert_eq!(map.flags(LEFT_CONTROL), FN);
        assert_eq!(map.flags(FN), LEFT_CONTROL);
    }

    #[test]
    fn ordinary_keys_do_not_change_flags() {
        let map = KeyMap::new(&[(AnsiA, AnsiB), (AnsiB, AnsiA)]).unwrap();
        assert_eq!(map.key(AnsiA), AnsiB);
        assert_eq!(map.key(AnsiB), AnsiA);
        assert_eq!(map.flags(LEFT_COMMAND | FN), LEFT_COMMAND | FN);
    }

    #[test]
    fn rejects_ambiguous_sources_and_incompatible_event_types() {
        assert!(KeyMap::new(&[(Option, Control), (Option, Command)]).is_err());
        assert!(KeyMap::new(&[(Command, AnsiA)]).is_err());
        assert!(KeyMap::new(&[(AnsiA, Control)]).is_err());
        assert!(KeyMap::new(&[(CapsLock, AnsiA)]).is_err());
    }
}
