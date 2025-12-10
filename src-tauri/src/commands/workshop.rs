//! Steam Workshop API commands for searching and browsing wallpapers.

use crate::steam::{SearchParams, SortType, WorkshopItem};
use crate::AppState;
use tauri::State;

use super::CommandResultExt;

#[tauri::command]
pub async fn search_workshop(
    query: Option<String>,
    page: u32,
    per_page: u32,
    tags: Vec<String>,
    sort_by: Option<String>,
    days: Option<u32>,
    state: State<'_, AppState>,
) -> Result<Vec<WorkshopItem>, String> {
    log::info!(
        "search_workshop called: query={:?}, page={}, per_page={}, tags={:?}, sort_by={:?}, days={:?}",
        query,
        page,
        per_page,
        tags,
        sort_by,
        days
    );

    let sort_type = parse_sort_type(sort_by.as_deref());

    let params = SearchParams {
        query,
        page,
        per_page,
        tags,
        sort_by: sort_type,
        days,
    };

    let items = state
        .workshop_client
        .search_items(params)
        .await
        .map_cmd_err("Failed to search workshop")?;

    let enriched_items = state
        .workshop_client
        .enrich_with_creator_names(items)
        .await
        .map_cmd_err("Failed to enrich creator names")?;

    log::info!("search_workshop returned {} items", enriched_items.len());
    for (i, item) in enriched_items.iter().take(3).enumerate() {
        log::info!(
            "  Item {}: {} by {} (ID: {})",
            i + 1,
            item.title,
            item.creator,
            item.publishedfileid
        );
    }

    Ok(enriched_items)
}

#[tauri::command]
pub async fn get_workshop_details(
    workshop_ids: Vec<String>,
    state: State<'_, AppState>,
) -> Result<Vec<WorkshopItem>, String> {
    let items = state
        .workshop_client
        .get_item_details(&workshop_ids)
        .await
        .map_cmd_err("Failed to get workshop details")?;

    state
        .workshop_client
        .enrich_with_creator_names(items)
        .await
        .map_cmd_err("Failed to enrich creator names")
}

#[tauri::command]
pub async fn get_popular_workshop(
    count: u32,
    sort_by: Option<String>,
    days: Option<u32>,
    state: State<'_, AppState>,
) -> Result<Vec<WorkshopItem>, String> {
    log::info!(
        "get_popular_workshop called: count={}, sort_by={:?}, days={:?}",
        count,
        sort_by,
        days
    );

    let sort_type = parse_sort_type(sort_by.as_deref());

    let params = SearchParams {
        query: None,
        page: 1,
        per_page: count,
        tags: Vec::new(),
        sort_by: sort_type,
        days,
    };

    let items = state
        .workshop_client
        .search_items(params)
        .await
        .map_cmd_err("Failed to get popular items")?;

    log::info!("get_popular_workshop returned {} items", items.len());
    for (i, item) in items.iter().take(3).enumerate() {
        log::info!(
            "  Item {}: {} (ID: {})",
            i + 1,
            item.title,
            item.publishedfileid
        );
    }

    Ok(items)
}

#[tauri::command]
pub async fn get_recent_workshop(
    count: u32,
    state: State<'_, AppState>,
) -> Result<Vec<WorkshopItem>, String> {
    state
        .workshop_client
        .get_recent_items(count)
        .await
        .map_cmd_err("Failed to get recent items")
}

#[tauri::command]
pub async fn unsubscribe_from_workshop(
    workshop_id: String,
    delete_files: Option<bool>,
    state: State<'_, AppState>,
) -> Result<(), String> {
    log::info!(
        "unsubscribe_from_workshop called: workshop_id={}, delete_files={:?}",
        workshop_id,
        delete_files
    );

    // Unsubscribe via Steam API
    state
        .workshop_client
        .unsubscribe_from_workshop(&workshop_id)
        .await
        .map_cmd_err("Failed to unsubscribe")?;

    // Delete local files if requested (default: true)
    if delete_files.unwrap_or(true) {
        let deleted = state
            .steam_session
            .delete_workshop_item(&workshop_id)
            .await
            .map_cmd_err("Failed to delete local files")?;

        log::info!(
            "Deleted {} local directory/directories for workshop item {}",
            deleted,
            workshop_id
        );
    }

    // Also remove from the library database
    match state.db.delete_wallpaper_by_workshop_id(&workshop_id).await {
        Ok(true) => log::info!("Removed wallpaper {} from library database", workshop_id),
        Ok(false) => log::debug!("Wallpaper {} was not in library database", workshop_id),
        Err(e) => log::warn!("Failed to remove from library database: {}", e),
    }

    log::info!(
        "Successfully unsubscribed from workshop item: {}",
        workshop_id
    );
    Ok(())
}

#[tauri::command]
pub async fn download_preview_image(
    url: String,
    state: State<'_, AppState>,
) -> Result<Vec<u8>, String> {
    state
        .workshop_client
        .download_preview_image(&url)
        .await
        .map_cmd_err("Failed to download preview")
}

/// Parse sort_by string to SortType enum
fn parse_sort_type(sort_by: Option<&str>) -> SortType {
    match sort_by {
        Some("recent") => SortType::RankedByPublicationDate,
        Some("trending") => SortType::RankedByTrend,
        _ => SortType::RankedByVote,
    }
}
