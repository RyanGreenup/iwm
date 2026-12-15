//! Core library for `iwm`.
//!
//! All logic lives here so that it can be tested without a process boundary.
//! The `cli` crate only parses arguments and prints results.
//!
//! The modules are layers: `domain` holds the data types and `service` holds
//! the operations on them. `tests/architecture.rs` fails if `domain` imports
//! `service`.

pub mod animation;
pub mod config;
mod domain;
pub mod hotkeys;
mod manager;
mod service;
mod window;
mod window_state;

pub use crate::domain::Sum;
#[cfg(target_os = "macos")]
pub use crate::manager::snapshot;
pub use crate::manager::{Layout, Manager, Workspace, WorkspaceId};
pub use crate::service::add;
pub use crate::window::Window;
pub use crate::window_state::WindowState;
pub use macos_desktop::{FocusKind, FocusPulse};
