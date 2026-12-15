//! Replay discrete logical key presses without a keyboard tap or a desktop.

use std::fmt;
use std::str::FromStr;

use macos_desktop::{Action, Binding, KeyCode, Modifiers, Rect};

use crate::config::BINDINGS;
use crate::hotkeys::{Command, Mode};
use crate::manager::plan;

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize)]
pub struct Shortcut {
    pub key: KeyCode,
    pub modifiers: Modifiers,
}

impl fmt::Display for Shortcut {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut len = self.key.name().len();
        for (name, _) in self.modifiers.iter_names() {
            write!(f, "{name}+")?;
            len += name.len() + 1;
        }
        f.write_str(self.key.name())?;
        for _ in len..f.width().unwrap_or_default() {
            f.write_str(" ")?;
        }
        Ok(())
    }
}

impl FromStr for Shortcut {
    type Err = String;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        let mut parts = input.split('+');
        let name = parts.next_back().unwrap_or_default();
        let key = KeyCode::from_name(name).ok_or_else(|| format!("unknown key '{name}'"))?;
        if key.is_modifier() {
            return Err("a shortcut needs a non-modifier key".into());
        }
        let mut modifiers = Modifiers::NONE;
        for part in parts {
            let flag = [
                ("cmd", Modifiers::COMMAND),
                ("command", Modifiers::COMMAND),
                ("ctrl", Modifiers::CONTROL),
                ("control", Modifiers::CONTROL),
                ("option", Modifiers::OPTION),
                ("alt", Modifiers::OPTION),
                ("shift", Modifiers::SHIFT),
                ("fn", Modifiers::FN),
            ]
            .into_iter()
            .find_map(|(name, flag)| name.eq_ignore_ascii_case(part).then_some(flag))
            .ok_or_else(|| format!("unknown modifier '{part}'"))?;
            if modifiers.contains(flag) {
                return Err(format!("duplicate modifier '{part}'"));
            }
            modifiers.insert(flag);
        }
        Ok(Self { key, modifiers })
    }
}

/// State after a press. An unbound shortcut passes through with no action.
#[derive(Clone, Copy, Debug, serde::Serialize)]
pub struct Step {
    pub shortcut: Shortcut,
    pub action: Option<Action<Mode, Command>>,
    pub mode: Mode,
    pub frame: Rect,
}

/// Replay default shortcuts from Normal mode. Each command starts at the previous
/// destination. Key output is recorded, not sent back through the bindings.
///
/// ```
/// use iwm::{Rect, simulate};
/// let frame = Rect { x: 0.0, y: 0.0, width: 800.0, height: 600.0 };
/// let keys = ["cmd+r".parse().unwrap(), "shift+h".parse().unwrap()];
/// assert_eq!(simulate(frame, &keys).last().unwrap().frame.width, 600.0);
/// ```
pub fn simulate(mut frame: Rect, keys: &[Shortcut]) -> impl Iterator<Item = Step> + '_ {
    let mut mode = Mode::default();
    keys.iter().map(move |&shortcut| {
        let action = Binding::find(BINDINGS, mode, shortcut.key, shortcut.modifiers)
            .map(|(_, binding)| binding.action);
        match action {
            Some(Action::SetMode(next)) => mode = next,
            Some(Action::Send(command)) => {
                frame = plan(command, frame).map_or(frame, |(target, _)| target);
            }
            Some(Action::Press(_)) | None => {}
        }
        Step {
            shortcut,
            action,
            mode,
            frame,
        }
    })
}
