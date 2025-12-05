//! Steam authentication and credential management commands.

use crate::steam::{AuthStatusInfo, SteamAuth};
use crate::AppState;
use tauri::State;

use super::CommandResultExt;

#[tauri::command]
pub async fn store_steam_credentials(
    username: String,
    password: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    log::info!("store_steam_credentials called for username: {}", username);

    state
        .steam_session
        .store_credentials(&username, &password)
        .await
        .map_cmd_err("Failed to store Steam credentials")?;

    log::info!("Steam credentials stored successfully");
    Ok(())
}

#[tauri::command]
pub async fn has_steam_credentials(state: State<'_, AppState>) -> Result<bool, String> {
    Ok(state.steam_session.has_stored_credentials().await)
}

#[tauri::command]
pub async fn delete_steam_credentials(state: State<'_, AppState>) -> Result<(), String> {
    log::info!("delete_steam_credentials called");

    state
        .steam_session
        .delete_credentials()
        .await
        .map_cmd_err("Failed to delete Steam credentials")?;

    log::info!("Steam credentials deleted successfully");
    Ok(())
}

#[tauri::command]
pub async fn authenticate_steam(
    username: String,
    password: String,
    store_credentials: bool,
    state: State<'_, AppState>,
) -> Result<(), String> {
    log::info!("authenticate_steam called for username: {}", username);

    state
        .steam_session
        .authenticate(&username, &password, store_credentials)
        .await
        .map_cmd_err("Authentication failed")?;

    log::info!("Steam authentication successful");
    Ok(())
}

#[tauri::command]
pub async fn get_steam_auth_status(state: State<'_, AppState>) -> Result<AuthStatusInfo, String> {
    let status = state.steam_session.get_status().await;
    let username = state.steam_session.get_username().await;
    let error = state.steam_session.get_error().await;
    let using_cached_auth = state.steam_session.is_using_cached_auth().await;
    let has_stored_credentials = state.steam_session.has_stored_credentials().await;

    Ok(AuthStatusInfo {
        status,
        username,
        error,
        using_cached_auth,
        has_stored_credentials,
    })
}

#[tauri::command]
pub async fn retry_steam_auth(state: State<'_, AppState>) -> Result<(), String> {
    log::info!("retry_steam_auth called");

    state
        .steam_session
        .retry_authentication()
        .await
        .map_cmd_err("Retry authentication failed")?;

    log::info!("Retry authentication successful");
    Ok(())
}

#[tauri::command]
pub async fn disconnect_steam(state: State<'_, AppState>) -> Result<(), String> {
    log::info!("disconnect_steam called");

    state
        .steam_session
        .disconnect()
        .await
        .map_cmd_err("Disconnect failed")?;

    log::info!("Steam session disconnected");
    Ok(())
}

#[tauri::command]
pub async fn check_steam_installation() -> Result<bool, String> {
    let auth = SteamAuth::new();
    Ok(auth.is_steam_installed())
}

#[tauri::command]
pub async fn check_steamcmd_installation() -> Result<bool, String> {
    let auth = SteamAuth::new();
    Ok(auth.is_steamcmd_available())
}
