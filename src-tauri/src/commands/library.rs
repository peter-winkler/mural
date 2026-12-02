//! Library database commands for managing downloaded wallpapers.

use crate::library::{Collection, LibraryStats, NewWallpaper, Wallpaper, WallpaperFilter};
use crate::AppState;
use directories::BaseDirs;
use std::path::PathBuf;
use tauri::State;

use super::CommandResultExt;

fn preview_cache_dir() -> Option<PathBuf> {
    BaseDirs::new().map(|b| b.data_dir().join("mural").join("previews"))
}

#[tauri::command]
pub async fn refresh_library_author_names(state: State<'_, AppState>) -> Result<u32, String> {
    log::info!("refresh_library_author_names called");

    let workshop_ids = state
        .db
        .get_all_workshop_ids()
        .await
        .map_cmd_err("Failed to get workshop IDs")?;

    if workshop_ids.is_empty() {
        log::info!("No wallpapers in library to refresh");
        return Ok(0);
    }

    log::info!(
        "Refreshing author names for {} wallpapers",
        workshop_ids.len()
    );

    let details = state
        .workshop_client
        .get_item_details(&workshop_ids)
        .await
        .map_cmd_err("Failed to get workshop details")?;

    let enriched_details = state
        .workshop_client
        .enrich_with_creator_names(details)
        .await
        .map_cmd_err("Failed to enrich creator names")?;

    let mut updated = 0;
    for item in enriched_details {
        match state
            .db
            .update_author(&item.publishedfileid, &item.creator)
            .await
        {
            Ok(_) => {
                log::info!(
                    "Updated author for {} to {}",
                    item.publishedfileid,
                    item.creator
                );
                updated += 1;
            }
            Err(e) => {
                log::error!(
                    "Failed to update author for {}: {}",
                    item.publishedfileid,
                    e
                );
            }
        }
    }

    log::info!("Successfully updated {} author names", updated);
    Ok(updated)
}

#[tauri::command]
pub async fn add_to_library(
    wallpaper: NewWallpaper,
    state: State<'_, AppState>,
) -> Result<i64, String> {
    log::info!(
        "add_to_library called: workshop_id={}",
        wallpaper.workshop_id
    );
    state
        .db
        .add_wallpaper(wallpaper)
        .await
        .map_cmd_err("Failed to add to library")
}

#[tauri::command]
pub async fn get_library_wallpaper(
    id: i64,
    state: State<'_, AppState>,
) -> Result<Option<Wallpaper>, String> {
    state
        .db
        .get_wallpaper(id)
        .await
        .map_cmd_err("Failed to get wallpaper")
}

#[tauri::command]
pub async fn get_library_wallpaper_by_workshop_id(
    workshop_id: String,
    state: State<'_, AppState>,
) -> Result<Option<Wallpaper>, String> {
    state
        .db
        .get_wallpaper_by_workshop_id(&workshop_id)
        .await
        .map_cmd_err("Failed to get wallpaper by workshop ID")
}

#[tauri::command]
pub async fn list_library(
    filter: WallpaperFilter,
    state: State<'_, AppState>,
) -> Result<Vec<Wallpaper>, String> {
    let mut wallpapers = state
        .db
        .list_wallpapers(filter)
        .await
        .map_cmd_err("Failed to list library")?;
    crate::library::models::attach_native_paths(&mut wallpapers);
    Ok(wallpapers)
}

#[tauri::command]
pub async fn set_preferred_engine(
    id: i64,
    engine: Option<String>,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state
        .db
        .set_preferred_engine(id, engine.as_deref())
        .await
        .map_cmd_err("Failed to save engine choice")
}

#[tauri::command]
pub async fn toggle_favorite(id: i64, state: State<'_, AppState>) -> Result<bool, String> {
    log::info!("toggle_favorite called: id={}", id);
    state
        .db
        .toggle_favorite(id)
        .await
        .map_cmd_err("Failed to toggle favorite")
}

#[tauri::command]
pub async fn delete_from_library(id: i64, state: State<'_, AppState>) -> Result<(), String> {
    log::info!("delete_from_library called: id={}", id);
    state
        .db
        .delete_wallpaper(id)
        .await
        .map_cmd_err("Failed to delete wallpaper")
}

#[tauri::command]
pub async fn create_collection(name: String, state: State<'_, AppState>) -> Result<i64, String> {
    log::info!("create_collection called: name={}", name);
    state
        .db
        .create_collection(&name)
        .await
        .map_cmd_err("Failed to create collection")
}

#[tauri::command]
pub async fn list_collections(state: State<'_, AppState>) -> Result<Vec<Collection>, String> {
    state
        .db
        .list_collections()
        .await
        .map_cmd_err("Failed to list collections")
}

#[tauri::command]
pub async fn delete_collection(id: i64, state: State<'_, AppState>) -> Result<(), String> {
    log::info!("delete_collection called: id={}", id);
    state
        .db
        .delete_collection(id)
        .await
        .map_cmd_err("Failed to delete collection")
}

#[tauri::command]
pub async fn add_to_collection(
    collection_id: i64,
    wallpaper_id: i64,
    state: State<'_, AppState>,
) -> Result<(), String> {
    log::info!(
        "add_to_collection called: collection_id={}, wallpaper_id={}",
        collection_id,
        wallpaper_id
    );
    state
        .db
        .add_to_collection(collection_id, wallpaper_id)
        .await
        .map_cmd_err("Failed to add to collection")
}

#[tauri::command]
pub async fn get_library_stats(state: State<'_, AppState>) -> Result<LibraryStats, String> {
    state
        .db
        .get_stats()
        .await
        .map_cmd_err("Failed to get stats")
}

/// Fetch fresh preview images from Steam for all library entries that still
/// have a CDN URL instead of a local file path, and cache them locally.
/// Returns the number of entries updated.
#[tauri::command]
pub async fn refresh_library_previews(state: State<'_, AppState>) -> Result<u32, String> {
    log::info!("refresh_library_previews called");

    let cdn_ids = state
        .db
        .get_cdn_preview_ids()
        .await
        .map_cmd_err("Failed to get CDN preview IDs")?;

    if cdn_ids.is_empty() {
        log::info!("No CDN previews to refresh");
        return Ok(0);
    }

    log::info!("Refreshing previews for {} entries", cdn_ids.len());

    let cache_dir = preview_cache_dir().ok_or("Failed to determine preview cache dir")?;
    tokio::fs::create_dir_all(&cache_dir)
        .await
        .map_cmd_err("Failed to create preview cache dir")?;

    let mut updated: u32 = 0;

    for chunk in cdn_ids.chunks(50) {
        let details = match state.workshop_client.get_item_details(chunk).await {
            Ok(d) => d,
            Err(e) => {
                log::warn!("Failed to fetch workshop details for chunk: {}", e);
                continue;
            }
        };

        for item in details {
            if item.preview_url.is_empty() {
                continue;
            }

            let bytes = match state
                .workshop_client
                .download_preview_image(&item.preview_url)
                .await
            {
                Ok(b) => b,
                Err(e) => {
                    log::warn!(
                        "Failed to download preview for {}: {}",
                        item.publishedfileid,
                        e
                    );
                    continue;
                }
            };

            let ext = if item.preview_url.to_lowercase().contains(".gif") {
                "gif"
            } else {
                "jpg"
            };
            let local_path = cache_dir.join(format!("{}.{}", item.publishedfileid, ext));

            if let Err(e) = tokio::fs::write(&local_path, &bytes).await {
                log::warn!(
                    "Failed to write preview for {}: {}",
                    item.publishedfileid,
                    e
                );
                continue;
            }

            match state
                .db
                .update_preview_path(&item.publishedfileid, &local_path.to_string_lossy())
                .await
            {
                Ok(_) => {
                    updated += 1;
                    log::debug!("Updated preview for {}", item.publishedfileid);
                }
                Err(e) => {
                    log::warn!(
                        "Failed to update preview path for {}: {}",
                        item.publishedfileid,
                        e
                    );
                }
            }
        }
    }

    log::info!("Successfully refreshed {} previews", updated);
    Ok(updated)
}
