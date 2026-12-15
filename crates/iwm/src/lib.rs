//! Window management, keyboard shortcuts and offline simulation for iwm.

pub mod animation;
pub mod config;
pub mod hotkeys;
pub mod layout;
mod manager;
mod simulation;
mod tags;
mod tiling;
mod window;
mod window_state;

#[cfg(target_os = "macos")]
pub use crate::manager::snapshot;
pub use crate::manager::{Layout, Manager, Workspace, WorkspaceId};
pub use crate::simulation::{Shortcut, Step, simulate};
pub use crate::tags::Tags;
pub use crate::tiling::Flow;
pub use crate::window::Window;
pub use crate::window_state::{Hiding, WindowState};
pub use macos_desktop::{Action, FocusKind, FocusPulse, Rect};
