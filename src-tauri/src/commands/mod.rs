//! Tauri command handlers organized by domain.
//!
//! This module contains all the Tauri command handlers split into logical groups:
//! - `workshop`: Steam Workshop API commands (search, details, previews)
//! - `download`: Wallpaper download commands
//! - `auth`: Steam authentication and credential commands
//! - `wallpaper`: Wallpaper playback control commands
//! - `library`: Library database commands
//! - `system`: System service and theme commands
//! - `logs`: Development logging commands

mod audio;
mod auth;
mod creator;
mod download;
mod library;
mod logs;
mod store;
mod system;
mod wallpaper;
mod workshop;

// Re-export all commands for use in the invoke_handler
pub use audio::*;
pub use auth::*;
pub use creator::*;
pub use download::*;
pub use library::*;
pub use logs::*;
pub use store::*;
pub use system::*;
pub use wallpaper::*;
pub use workshop::*;

use std::fmt::Display;

/// Helper function to handle command errors with consistent logging and formatting.
///
/// This reduces boilerplate in command handlers by providing a standardized way
/// to convert errors to strings while logging them.
pub fn handle_error<E: Display>(error: E, context: &str) -> String {
    let msg = format!("{}: {}", context, error);
    log::error!("{}", msg);
    msg
}

/// Extension trait for Result to easily convert errors with logging.
pub trait CommandResultExt<T, E: Display> {
    /// Maps the error to a String, logging it with the given context.
    fn map_cmd_err(self, context: &str) -> Result<T, String>;
}

impl<T, E: Display> CommandResultExt<T, E> for Result<T, E> {
    fn map_cmd_err(self, context: &str) -> Result<T, String> {
        self.map_err(|e| handle_error(e, context))
    }
}
