//! Start-at-login and theme commands.

use crate::system::{get_gtk_theme_colors, GtkThemeColors, SystemService};
use crate::AppState;
use tauri::State;

use super::CommandResultExt;

/// Whether the wallpaper starts at login (the systemd user unit is enabled).
#[tauri::command]
pub async fn get_start_at_login() -> Result<bool, String> {
    let status = SystemService::get_service_status();
    Ok(status.installed && status.enabled)
}

/// Turn starting at login on (installing the unit if needed) or off.
#[tauri::command]
pub async fn set_start_at_login(state: State<'_, AppState>, enabled: bool) -> Result<(), String> {
    if enabled {
        if !SystemService::get_service_status().installed {
            let lwe_path = state.wallpaper_manager.get_linux_wallpaperengine_path();
            SystemService::install_service(&lwe_path).map_cmd_err("Failed to set up start at login")?;
        }
        SystemService::enable_service().map_cmd_err("Failed to turn on start at login")
    } else {
        SystemService::disable_service().map_cmd_err("Failed to turn off start at login")
    }
}

#[tauri::command]
pub async fn get_theme_colors() -> Result<GtkThemeColors, String> {
    Ok(get_gtk_theme_colors())
}

/// Check if running on a tiling window manager (Hyprland, Sway, i3, etc.)
/// These WMs typically provide their own window decorations, so we hide ours.
#[tauri::command]
pub async fn is_tiling_wm() -> bool {
    // Check for Hyprland
    if std::env::var("HYPRLAND_INSTANCE_SIGNATURE").is_ok() {
        return true;
    }

    // Check XDG_CURRENT_DESKTOP for known tiling WMs
    if let Ok(desktop) = std::env::var("XDG_CURRENT_DESKTOP") {
        let desktop_lower = desktop.to_lowercase();
        if desktop_lower.contains("hyprland")
            || desktop_lower.contains("sway")
            || desktop_lower.contains("i3")
            || desktop_lower.contains("bspwm")
            || desktop_lower.contains("dwm")
            || desktop_lower.contains("awesome")
            || desktop_lower.contains("qtile")
            || desktop_lower.contains("xmonad")
            || desktop_lower.contains("herbstluftwm")
        {
            return true;
        }
    }

    // Check XDG_SESSION_DESKTOP as fallback
    if let Ok(session) = std::env::var("XDG_SESSION_DESKTOP") {
        let session_lower = session.to_lowercase();
        if session_lower.contains("hyprland")
            || session_lower.contains("sway")
            || session_lower.contains("i3")
        {
            return true;
        }
    }

    false
}
