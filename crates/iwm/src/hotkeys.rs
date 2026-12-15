//! Default keyboard shortcuts for the window manager.

use std::os::unix::thread;

use macos_desktop::{Action, Binding, HotkeyTapError, KeyCode, Modifiers};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Mode {
    #[default]
    Normal,
    Resize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Command {
    ResizeLeft,
    ResizeRight,
}

/// Command+R enters resize mode. Escape returns to normal mode.
/// Hold H or L to resize at the macOS keyboard repeat rate.
/// In normal mode, Caps Lock also sends Escape. Caps Lock still toggles.
pub const BINDINGS: [Binding<Mode, Command>; 5] = {
    use Action::{Press, Send, SetMode};
    use Command::{ResizeLeft, ResizeRight};
    use KeyCode::{AnsiH, AnsiL, AnsiR, CapsLock, Escape};
    use Mode::{Normal, Resize};

    [
        Binding::new(Normal, Modifiers::COMMAND, AnsiR, SetMode(Resize)),
        Binding::new(Normal, Modifiers::NONE, CapsLock, Press(Escape)),
        Binding::new(Resize, Modifiers::NONE, AnsiH, Send(ResizeLeft)).repeatable(),
        Binding::new(Resize, Modifiers::NONE, AnsiL, Send(ResizeRight)).repeatable(),
        Binding::new(Resize, Modifiers::NONE, Escape, SetMode(Normal)),
    ]
};

/// PC layout: Control, Super (Command), Alt (Option), Space. Globe stays in place.
/// Pass this to `install_with_remaps` instead of changing system preferences.
pub const PC_LAYOUT: [(KeyCode, KeyCode); 4] = [
    (KeyCode::Option, KeyCode::Command),
    (KeyCode::Command, KeyCode::Option),
    (KeyCode::RightOption, KeyCode::RightCommand),
    (KeyCode::RightCommand, KeyCode::RightOption),
];

/// Install the default shortcuts on the current thread's run loop.
///
/// # Errors
///
/// Returns the installation error if macOS cannot start the tap.
#[cfg(target_os = "macos")]
pub fn install(
    sender: std::sync::mpsc::Sender<macos_desktop::HotkeyEvent<Command>>,
) -> Result<macos_desktop::HotkeyTap<Command>, macos_desktop::HotkeyTapError> {
    macos_desktop::HotkeyTap::install(BINDINGS, sender)
}

/// Install the default shortcuts on a custom keyboard layout.
///
/// # Errors
///
/// Returns an error for invalid mappings or if macOS cannot start the tap.
#[cfg(target_os = "macos")]
pub fn install_with_remaps(
    remaps: &[(KeyCode, KeyCode)],
    sender: std::sync::mpsc::Sender<macos_desktop::HotkeyEvent<Command>>,
) -> Result<macos_desktop::HotkeyTap<Command>, macos_desktop::HotkeyTapError> {
    macos_desktop::HotkeyTap::install_with_remaps(BINDINGS, remaps, sender)
}

struct WorkspaceId {
    id: String,
}

impl WorkspaceId {
    pub fn id(&self) -> &str {
        &self.id
    }
}

struct WindowId {
    id: String
}

impl WindowId {
    fn id(&self) -> &str {
        &self.id
    }
}


struct  Window {
    id: WindowId,
    title: String,
    app: String,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    floating: bool,
    focused: bool,
    active: bool,
    contains_cursor: bool,
    minimized: bool,
    fullscreen: bool,

    // hidden: bool,
    // sticky: bool,
    // pid: i32,
    // workspace_id: Option<WorkspaceId>,
    // These could be handy
    // created_at: std::time::Instant,
    // updated_at: std::time::Instant,
    // last_focused: Option<std::time::Instant>,
    // tags: Vec<Tag>,
    // always_on_top: bool,

}

enum Layout {
    Fibonacci,
    // MasterStack,
    // Floating,
    // Tiling,
    // Fullscreen,
    // Stacked,
}

struct Workspace {
    id: WorkspaceId,
    windows: Vec<WindowId>,
    focused: Option<WindowId>,
    layout: Layout,
}
struct Manager {
    // TODO: evaluate hashmap for this
    workspaces: Vec<Workspace>,
    active_workspace: usize,
    focus_history: Vec<WindowId>,
    layout: Layout,
    master_ratio: f64,
}

fn run() -> Result<(), HotkeyTapError> {
    let (sender, receiver) = mpsc::channel();
    let tap = install(sender)?;
    let worker = thread::spawn(move || {
        let mut manager = Manager
    })
}
