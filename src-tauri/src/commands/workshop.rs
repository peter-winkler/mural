//! Steam Workshop API commands for searching and browsing wallpapers.

use crate::steam::WorkshopItem;
use crate::AppState;
use tauri::State;

use super::CommandResultExt;

#[tauri::command]
pub async fn get_workshop_details(
    workshop_ids: Vec<String>,
    state: State<'_, AppState>,
) -> Result<Vec<WorkshopItem>, String> {
    let items = state
        .steam
        .workshop
        .get_item_details(&workshop_ids)
        .await
        .map_cmd_err("Failed to get workshop details")?;

    state
        .steam
        .workshop
        .enrich_with_creator_names(items)
        .await
        .map_cmd_err("Failed to enrich creator names")
}

#[tauri::command]
pub async fn unsubscribe_from_workshop(
    workshop_id: String,
    delete_files: Option<bool>,
    state: State<'_, AppState>,
) -> Result<crate::steam::Unsubscribed, String> {
    log::info!(
        "unsubscribe_from_workshop called: workshop_id={}, delete_files={:?}",
        workshop_id,
        delete_files
    );

    // Steam applies a key's unsubscribe to the key's owner; `Steam` only asks
    // when that is the signed-in account, and says when it didn't.
    let unsubscribed = state
        .steam
        .unsubscribe(&workshop_id)
        .await
        .map_cmd_err("Failed to unsubscribe")?;

    // Delete local files if requested (default: true)
    if delete_files.unwrap_or(true) {
        let deleted = state
            .steam
            .session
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
        "Removed workshop item {} (Steam subscription: {:?})",
        workshop_id,
        unsubscribed
    );
    Ok(unsubscribed)
}

/// Browse the Workshop with every filter and ordering Steam supports.
#[tauri::command]
pub async fn query_workshop(
    query: crate::steam::query::WorkshopQuery,
    state: State<'_, AppState>,
) -> Result<crate::steam::query::WorkshopPage, String> {
    let mut page = state
        .steam
        .workshop
        .query(&query)
        .await
        .map_cmd_err("Workshop search failed")?;
    page.items = state
        .steam
        .workshop
        .enrich_with_creator_names(page.items)
        .await
        .map_cmd_err("Failed to enrich creator names")?;
    Ok(page)
}

/// Wallpaper Engine's curated Discover rows (creators, themes, collections).
/// Empty when the feed is unreachable; Mural's own rows still show.
#[tauri::command]
pub async fn get_workshop_discover(
    state: State<'_, AppState>,
) -> Result<Vec<crate::steam::query::DiscoverEntry>, String> {
    let client = &state.steam.workshop;
    Ok(client.discover_feed().await)
}

/// Full details (tags, votes, creator names) for specific items, e.g. Discover covers.
#[tauri::command]
pub async fn get_workshop_items(
    ids: Vec<String>,
    state: State<'_, AppState>,
) -> Result<Vec<WorkshopItem>, String> {
    let items = state
        .steam
        .workshop
        .get_details_full(&ids)
        .await
        .map_cmd_err("Failed to load Workshop items")?;
    state
        .steam
        .workshop
        .enrich_with_creator_names(items)
        .await
        .map_cmd_err("Failed to enrich creator names")
}
