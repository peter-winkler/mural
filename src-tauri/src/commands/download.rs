//! Wallpaper download commands.

use crate::library::models::NewWallpaper;
use crate::{AppState, DownloadProgress, DownloadStatus};
use std::path::Path;
use tauri::State;

use super::CommandResultExt;

/// Wallpaper info parsed from project.json
struct WallpaperInfo {
    title: String,
    description: String,
    tags: Vec<String>,
    preview_path: Option<String>,
    dependency: Option<String>,
}

/// Parse project.json to get wallpaper info
fn parse_project_json(wallpaper_path: &Path) -> Option<WallpaperInfo> {
    let project_json = wallpaper_path.join("project.json");
    if !project_json.exists() {
        return None;
    }

    let content = std::fs::read_to_string(&project_json).ok()?;
    let json: serde_json::Value = serde_json::from_str(&content).ok()?;

    let title = json
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or("Unknown")
        .to_string();

    let description = json
        .get("description")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    let tags = json
        .get("tags")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();

    let preview_path = json
        .get("preview")
        .and_then(|v| v.as_str())
        .map(|p| wallpaper_path.join(p).to_string_lossy().to_string());

    let dependency = json
        .get("dependency")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(String::from);

    Some(WallpaperInfo {
        title,
        description,
        tags,
        preview_path,
        dependency,
    })
}

/// Reports DepotDownloader's percentage as the item's progress message.
fn progress_reporter(state: &AppState, workshop_id: &str) -> Box<dyn Fn(f32) + Send + Sync> {
    let progress = state.download_progress.clone();
    let id = workshop_id.to_string();
    Box::new(move |pct| {
        let (progress, id) = (progress.clone(), id.clone());
        tokio::spawn(async move {
            if let Some(p) = progress.write().await.get_mut(&id) {
                if p.status == DownloadStatus::Downloading {
                    p.message = Some(format!("Downloading… {pct:.0}%"));
                }
            }
        });
    })
}

#[tauri::command]
pub async fn download_wallpaper(
    workshop_id: String,
    state: State<'_, AppState>,
) -> Result<String, String> {
    log::info!("download_wallpaper called: workshop_id={}", workshop_id);

    if state.steam.session.account().await.is_none() {
        return Err("Sign in to Steam in Settings to download wallpapers".to_string());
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
        .steam
        .session
        .download_workshop_item(&workshop_id, Some(progress_reporter(&state, &workshop_id)))
        .await;

    match result {
        Ok(path) => {
            log::info!("Download successful: {:?}", path);

            // Parse project.json for wallpaper info
            let wallpaper_info = parse_project_json(&path);

            // Check for dependencies and download them
            if let Some(ref info) = wallpaper_info {
                if let Some(ref dep_id) = info.dependency {
                    log::info!("Wallpaper has dependency: {}", dep_id);

                    // Check if dependency is already downloaded
                    let dep_downloaded = state
                        .steam
                        .session
                        .is_item_downloaded(dep_id)
                        .await
                        .unwrap_or(false);

                    if !dep_downloaded {
                        log::info!("Downloading dependency: {}", dep_id);
                        state
                            .set_download_progress(
                                &workshop_id,
                                DownloadStatus::Downloading,
                                Some(format!("Downloading dependency {}...", dep_id)),
                            )
                            .await;

                        match state.steam.session.download_workshop_item(dep_id, None).await {
                            Ok(dep_path) => {
                                log::info!("Dependency downloaded: {:?}", dep_path);
                            }
                            Err(e) => {
                                log::warn!("Failed to download dependency {}: {}", dep_id, e);
                                // Don't fail the main download, just warn
                            }
                        }
                    } else {
                        log::info!("Dependency {} already downloaded", dep_id);
                    }
                }
            }

            // Add wallpaper to library if not already present
            let already_in_library = state
                .db
                .get_wallpaper_by_workshop_id(&workshop_id)
                .await
                .ok()
                .flatten()
                .is_some();

            if !already_in_library {
                let new_wallpaper = NewWallpaper {
                    workshop_id: workshop_id.clone(),
                    title: wallpaper_info
                        .as_ref()
                        .map(|i| i.title.clone())
                        .unwrap_or_else(|| "Unknown".to_string()),
                    description: wallpaper_info
                        .as_ref()
                        .map(|i| i.description.clone())
                        .unwrap_or_default(),
                    author: "Unknown".to_string(), // Will be enriched later via sync
                    file_path: path.to_string_lossy().to_string(),
                    preview_path: wallpaper_info.as_ref().and_then(|i| i.preview_path.clone()),
                    tags: wallpaper_info
                        .as_ref()
                        .map(|i| i.tags.clone())
                        .unwrap_or_default(),
                    source: "steam_workshop".to_string(),
                    mural_version: None,
                };

                match state.db.add_wallpaper(new_wallpaper).await {
                    Ok(id) => log::info!("Added wallpaper to library with id: {}", id),
                    Err(e) => log::warn!("Failed to add wallpaper to library: {}", e),
                }
                // A new scene gets its native version without a Convert press.
                crate::wallpaper::we::auto::convert_in_background(path.clone());
            }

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
        .steam
        .session
        .is_item_downloaded(&workshop_id)
        .await
        .map_cmd_err("Failed to check download status")
}

/// Which of these Workshop items are downloaded, in one call (a Browse page
/// asked once per item before).
#[tauri::command]
pub async fn are_wallpapers_downloaded(
    workshop_ids: Vec<String>,
    state: State<'_, AppState>,
) -> Result<std::collections::HashMap<String, bool>, String> {
    let mut downloaded = std::collections::HashMap::with_capacity(workshop_ids.len());
    for id in workshop_ids {
        let is = state
            .steam
            .session
            .is_item_downloaded(&id)
            .await
            .map_cmd_err("Failed to check download status")?;
        downloaded.insert(id, is);
    }
    Ok(downloaded)
}

#[tauri::command]
pub async fn list_downloaded_wallpapers(state: State<'_, AppState>) -> Result<Vec<String>, String> {
    state
        .steam
        .session
        .list_downloaded_items()
        .await
        .map_cmd_err("Failed to list downloaded items")
}

#[tauri::command]
pub async fn get_wallpaper_path(
    workshop_id: String,
    state: State<'_, AppState>,
) -> Result<String, String> {
    log::info!("get_wallpaper_path called for workshop_id: {}", workshop_id);

    let path = state
        .steam
        .session
        .get_item_path(&workshop_id)
        .await
        .map_cmd_err("Failed to get wallpaper path")?;

    let path_str = path.to_string_lossy().to_string();
    log::info!("get_wallpaper_path returning: {}", path_str);
    Ok(path_str)
}
