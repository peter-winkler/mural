//! Start-at-login, theme, and API key commands.

use crate::steam::api::{delete_api_key, get_api_key_from_keyring, has_api_key, store_api_key};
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

// ============================================================================
// Steam API Key Management
// ============================================================================

/// Check if a Steam API key is configured
#[tauri::command]
pub async fn has_steam_api_key() -> bool {
    has_api_key()
}

/// Get the Steam API key (returns masked version for display, or None if not set)
#[tauri::command]
pub async fn get_steam_api_key_masked() -> Option<String> {
    get_api_key_from_keyring().map(|key| {
        if key.len() > 8 {
            format!("{}...{}", &key[..4], &key[key.len() - 4..])
        } else {
            "*".repeat(key.len())
        }
    })
}

/// Set the Steam API key (stores in system keyring)
#[tauri::command]
pub async fn set_steam_api_key(api_key: String, state: State<'_, AppState>) -> Result<(), String> {
    log::info!("set_steam_api_key called");

    // Store in keyring
    store_api_key(&api_key).map_err(|e| format!("Failed to store API key: {}", e))?;

    // Update the workshop client with the new key
    state.workshop_client.set_api_key(Some(api_key)).await;

    Ok(())
}

/// Clear the Steam API key
#[tauri::command]
pub async fn clear_steam_api_key(state: State<'_, AppState>) -> Result<(), String> {
    log::info!("clear_steam_api_key called");

    // Delete from keyring
    delete_api_key().map_err(|e| format!("Failed to delete API key: {}", e))?;

    // Clear from workshop client
    state.workshop_client.set_api_key(None).await;

    Ok(())
}
