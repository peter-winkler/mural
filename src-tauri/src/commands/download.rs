//! Wallpaper download commands.

use crate::{AppState, DownloadProgress, DownloadStatus};
use tauri::State;

use super::CommandResultExt;

#[tauri::command]
pub async fn download_wallpaper(
    workshop_id: String,
    state: State<'_, AppState>,
) -> Result<String, String> {
    log::info!("download_wallpaper called: workshop_id={}", workshop_id);

    // Check if we have stored credentials
    if !state.steam_session.has_stored_credentials().await {
        log::error!("No Steam credentials configured");
        return Err(
            "No Steam credentials configured. Please configure your Steam credentials in Settings."
                .to_string(),
        );
    }

    // Set initial progress state
    state
        .set_download_progress(
            &workshop_id,
            DownloadStatus::Connecting,
            Some("Connecting to Steam...".to_string()),
        )
        .await;

    log::info!("Downloading workshop item: {}", workshop_id);

    // Update to downloading status
    state
        .set_download_progress(
            &workshop_id,
            DownloadStatus::Downloading,
            Some("Downloading...".to_string()),
        )
        .await;

    let result = state
        .steam_session
        .download_workshop_item(&workshop_id)
        .await;

    match result {
        Ok(path) => {
            log::info!("Download successful: {:?}", path);
            state
                .set_download_progress(
                    &workshop_id,
                    DownloadStatus::Complete,
                    Some("Download complete".to_string()),
                )
                .await;
            Ok(path.to_string_lossy().to_string())
        }
        Err(e) => {
            log::error!("download_workshop_item failed: {}", e);
            state
                .set_download_progress(&workshop_id, DownloadStatus::Failed, Some(e.to_string()))
                .await;
            Err(format!("Failed to download wallpaper: {}", e))
        }
    }
}

#[tauri::command]
pub async fn get_download_progress(
    workshop_id: String,
    state: State<'_, AppState>,
) -> Result<Option<DownloadProgress>, String> {
    let progress = state.download_progress.read().await;
    Ok(progress.get(&workshop_id).cloned())
}

#[tauri::command]
pub async fn is_wallpaper_downloaded(
    workshop_id: String,
    state: State<'_, AppState>,
) -> Result<bool, String> {
    state
        .steam_session
        .is_item_downloaded(&workshop_id)
        .await
        .map_cmd_err("Failed to check download status")
}

#[tauri::command]
pub async fn list_downloaded_wallpapers(state: State<'_, AppState>) -> Result<Vec<String>, String> {
    state
        .steam_session
        .list_downloaded_items()
        .await
        .map_cmd_err("Failed to list downloaded items")
}

#[tauri::command]
pub async fn get_wallpaper_path(
    workshop_id: String,
    state: State<'_, AppState>,
) -> Result<String, String> {
    log::info!(
        "get_wallpaper_path called for workshop_id: {}",
        workshop_id
    );

    let path = state
        .steam_session
        .get_item_path(&workshop_id)
        .await
        .map_cmd_err("Failed to get wallpaper path")?;

    let path_str = path.to_string_lossy().to_string();
    log::info!("get_wallpaper_path returning: {}", path_str);
    Ok(path_str)
}
