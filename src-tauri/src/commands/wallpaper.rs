//! Wallpaper playback control commands.

use crate::system::SystemService;
use crate::wallpaper::{WallpaperConfig, WallpaperWarning};
use crate::AppState;
use tauri::State;

use super::CommandResultExt;

#[tauri::command]
pub async fn start_wallpaper(
    wallpaper_path: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    log::info!("start_wallpaper called with path: '{}'", wallpaper_path);

    if wallpaper_path.is_empty() {
        log::error!("start_wallpaper called with empty path!");
        return Err("Wallpaper path cannot be empty".to_string());
    }

    // Save the wallpaper path so the service can use it on restart
    SystemService::save_current_wallpaper(&wallpaper_path)
        .map_cmd_err("Failed to save wallpaper config")?;

    state
        .wallpaper_manager
        .start_wallpaper(&wallpaper_path)
        .map_cmd_err("Failed to start wallpaper")
}

#[tauri::command]
pub async fn stop_wallpaper(state: State<'_, AppState>) -> Result<(), String> {
    log::info!("stop_wallpaper called");
    state
        .wallpaper_manager
        .stop_wallpaper()
        .map_cmd_err("Failed to stop wallpaper")
}

#[tauri::command]
pub async fn pause_wallpaper(state: State<'_, AppState>) -> Result<(), String> {
    log::info!("pause_wallpaper called");
    state
        .wallpaper_manager
        .pause_wallpaper()
        .map_cmd_err("Failed to pause wallpaper")
}

#[tauri::command]
pub async fn resume_wallpaper(state: State<'_, AppState>) -> Result<(), String> {
    log::info!("resume_wallpaper called");
    state
        .wallpaper_manager
        .resume_wallpaper()
        .map_cmd_err("Failed to resume wallpaper")
}

#[tauri::command]
pub async fn is_wallpaper_running(state: State<'_, AppState>) -> Result<bool, String> {
    Ok(state.wallpaper_manager.is_running())
}

#[tauri::command]
pub async fn get_current_wallpaper(state: State<'_, AppState>) -> Result<Option<String>, String> {
    Ok(state.wallpaper_manager.get_current_wallpaper())
}

#[tauri::command]
pub async fn detect_running_wallpaper(state: State<'_, AppState>) -> Result<Option<String>, String> {
    state
        .wallpaper_manager
        .detect_running_wallpaper()
        .map_cmd_err("Failed to detect running wallpaper")
}

#[tauri::command]
pub async fn update_wallpaper_config(
    config: WallpaperConfig,
    state: State<'_, AppState>,
) -> Result<(), String> {
    log::info!("update_wallpaper_config called: {:?}", config);

    // Save config to disk for persistence
    if let Err(e) = config.save() {
        log::error!("Failed to save config to disk: {}", e);
    }

    state.wallpaper_manager.update_config(config);
    Ok(())
}

#[tauri::command]
pub async fn get_wallpaper_config(state: State<'_, AppState>) -> Result<WallpaperConfig, String> {
    Ok(state.wallpaper_manager.get_config())
}

// Preview commands

#[tauri::command]
pub async fn start_preview(
    wallpaper_path: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    log::info!("start_preview called with path: '{}'", wallpaper_path);
    state
        .wallpaper_manager
        .start_preview(&wallpaper_path)
        .map_cmd_err("Failed to start preview")
}

#[tauri::command]
pub async fn stop_preview(state: State<'_, AppState>) -> Result<(), String> {
    log::info!("stop_preview called");
    state
        .wallpaper_manager
        .stop_preview()
        .map_cmd_err("Failed to stop preview")
}

#[tauri::command]
pub async fn is_preview_running(state: State<'_, AppState>) -> Result<bool, String> {
    Ok(state.wallpaper_manager.is_preview_running())
}

// Warnings commands

#[tauri::command]
pub async fn get_wallpaper_warnings(
    state: State<'_, AppState>,
) -> Result<Vec<WallpaperWarning>, String> {
    Ok(state.wallpaper_manager.get_warnings())
}

#[tauri::command]
pub async fn clear_wallpaper_warnings(state: State<'_, AppState>) -> Result<(), String> {
    state.wallpaper_manager.clear_warnings();
    Ok(())
}

#[tauri::command]
pub async fn is_using_service(state: State<'_, AppState>) -> Result<bool, String> {
    Ok(state.wallpaper_manager.is_using_service())
}
