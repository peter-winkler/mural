//! System service and theme commands.

use crate::system::{get_gtk_theme_colors, GtkThemeColors, ServiceStatus, SystemService};
use crate::AppState;
use tauri::State;

use super::CommandResultExt;

#[tauri::command]
pub async fn install_service(state: State<'_, AppState>) -> Result<(), String> {
    log::info!("install_service called");
    let lwe_path = state.wallpaper_manager.get_linux_wallpaperengine_path();
    SystemService::install_service(&lwe_path).map_cmd_err("Failed to install service")
}

#[tauri::command]
pub async fn enable_service() -> Result<(), String> {
    log::info!("enable_service called");
    SystemService::enable_service().map_cmd_err("Failed to enable service")
}

#[tauri::command]
pub async fn disable_service() -> Result<(), String> {
    log::info!("disable_service called");
    SystemService::disable_service().map_cmd_err("Failed to disable service")
}

#[tauri::command]
pub async fn start_service() -> Result<(), String> {
    log::info!("start_service called");
    SystemService::start_service().map_cmd_err("Failed to start service")
}

#[tauri::command]
pub async fn stop_service() -> Result<(), String> {
    log::info!("stop_service called");
    SystemService::stop_service().map_cmd_err("Failed to stop service")
}

#[tauri::command]
pub async fn get_service_status() -> Result<ServiceStatus, String> {
    Ok(SystemService::get_service_status())
}

#[tauri::command]
pub async fn get_theme_colors() -> Result<GtkThemeColors, String> {
    Ok(get_gtk_theme_colors())
}
