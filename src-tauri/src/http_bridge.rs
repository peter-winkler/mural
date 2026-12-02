// HTTP Bridge Server for Browser Development
// This module provides an HTTP API that mirrors all Tauri commands
// enabling development and debugging in a regular web browser

#[cfg(feature = "http-bridge")]
use crate::AppState;

#[cfg(feature = "http-bridge")]
use crate::steam::SteamCredentials;

#[cfg(feature = "http-bridge")]
use axum::{
    extract::{Json, State as AxumState},
    http::{HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
    Router,
};

#[cfg(feature = "http-bridge")]
use serde::{Deserialize, Serialize};

#[cfg(feature = "http-bridge")]
use std::sync::Arc;

#[cfg(feature = "http-bridge")]
use tower_http::cors::{Any, CorsLayer};

// Unified error response
#[cfg(feature = "http-bridge")]
#[derive(Serialize)]
struct ErrorResponse {
    error: String,
}

#[cfg(feature = "http-bridge")]
impl IntoResponse for ErrorResponse {
    fn into_response(self) -> Response {
        (StatusCode::INTERNAL_SERVER_ERROR, Json(self)).into_response()
    }
}

// Request/Response types for each command
#[cfg(feature = "http-bridge")]
#[derive(Deserialize)]
struct SearchWorkshopRequest {
    query: Option<String>,
    page: u32,
    #[serde(rename = "perPage")]
    per_page: u32,
    tags: Vec<String>,
    #[serde(rename = "sortBy")]
    sort_by: Option<String>,
}

#[cfg(feature = "http-bridge")]
#[derive(Deserialize)]
struct WorkshopDetailsRequest {
    #[serde(rename = "workshopIds")]
    workshop_ids: Vec<String>,
}

#[cfg(feature = "http-bridge")]
#[derive(Deserialize)]
struct PopularWorkshopRequest {
    count: u32,
    #[serde(rename = "sortBy")]
    sort_by: Option<String>,
}

#[cfg(feature = "http-bridge")]
#[derive(Deserialize)]
struct RecentWorkshopRequest {
    count: u32,
}

#[cfg(feature = "http-bridge")]
#[derive(Deserialize)]
struct DownloadPreviewRequest {
    url: String,
}

#[cfg(feature = "http-bridge")]
#[derive(Deserialize)]
struct WorkshopIdRequest {
    #[serde(rename = "workshopId")]
    workshop_id: String,
}

#[cfg(feature = "http-bridge")]
#[derive(Deserialize)]
struct SteamCredentialsRequest {
    username: String,
    password: String,
    shared_secret: Option<String>,
}

#[cfg(feature = "http-bridge")]
#[derive(Deserialize)]
struct AddToLibraryRequest {
    wallpaper: crate::library::NewWallpaper,
}

#[cfg(feature = "http-bridge")]
#[derive(Deserialize)]
struct WallpaperPathRequest {
    #[serde(rename = "wallpaperPath")]
    wallpaper_path: String,
}

#[cfg(feature = "http-bridge")]
#[derive(Deserialize)]
struct LibraryIdRequest {
    id: i64,
}

#[cfg(feature = "http-bridge")]
#[derive(Deserialize)]
struct CollectionNameRequest {
    name: String,
}

#[cfg(feature = "http-bridge")]
#[derive(Deserialize)]
struct AddToCollectionRequest {
    #[serde(rename = "collectionId")]
    collection_id: i64,
    #[serde(rename = "wallpaperId")]
    wallpaper_id: i64,
}

#[cfg(feature = "http-bridge")]
#[derive(Deserialize)]
struct InstallServiceRequest {
    #[serde(rename = "executablePath")]
    executable_path: String,
}

// HTTP Handlers - These mirror the Tauri commands
#[cfg(feature = "http-bridge")]
async fn handle_search_workshop(
    AxumState(state): AxumState<Arc<AppState>>,
    Json(req): Json<SearchWorkshopRequest>,
) -> Result<Json<Vec<crate::steam::WorkshopItem>>, ErrorResponse> {
    let sort_type = match req.sort_by.as_deref() {
        Some("recent") => crate::steam::SortType::RankedByPublicationDate,
        Some("trending") => crate::steam::SortType::RankedByTrend,
        _ => crate::steam::SortType::RankedByVote,
    };

    let params = crate::steam::SearchParams {
        query: req.query,
        page: req.page,
        per_page: req.per_page,
        tags: req.tags,
        sort_by: sort_type,
    };

    state
        .workshop_client
        .search_items(params)
        .await
        .map(Json)
        .map_err(|e| ErrorResponse {
            error: format!("Failed to search workshop: {}", e),
        })
}

#[cfg(feature = "http-bridge")]
async fn handle_get_workshop_details(
    AxumState(state): AxumState<Arc<AppState>>,
    Json(req): Json<WorkshopDetailsRequest>,
) -> Result<Json<Vec<crate::steam::WorkshopItem>>, ErrorResponse> {
    state
        .workshop_client
        .get_item_details(&req.workshop_ids)
        .await
        .map(Json)
        .map_err(|e| ErrorResponse {
            error: format!("Failed to get workshop details: {}", e),
        })
}

#[cfg(feature = "http-bridge")]
async fn handle_get_popular_workshop(
    AxumState(state): AxumState<Arc<AppState>>,
    Json(req): Json<PopularWorkshopRequest>,
) -> Result<Json<Vec<crate::steam::WorkshopItem>>, ErrorResponse> {
    let sort_type = match req.sort_by.as_deref() {
        Some("recent") => crate::steam::SortType::RankedByPublicationDate,
        Some("trending") => crate::steam::SortType::RankedByTrend,
        _ => crate::steam::SortType::RankedByVote,
    };

    let params = crate::steam::SearchParams {
        query: None,
        page: 1,
        per_page: req.count,
        tags: Vec::new(),
        sort_by: sort_type,
    };

    state
        .workshop_client
        .search_items(params)
        .await
        .map(Json)
        .map_err(|e| ErrorResponse {
            error: format!("Failed to get popular items: {}", e),
        })
}

#[cfg(feature = "http-bridge")]
async fn handle_get_recent_workshop(
    AxumState(state): AxumState<Arc<AppState>>,
    Json(req): Json<RecentWorkshopRequest>,
) -> Result<Json<Vec<crate::steam::WorkshopItem>>, ErrorResponse> {
    state
        .workshop_client
        .get_recent_items(req.count)
        .await
        .map(Json)
        .map_err(|e| ErrorResponse {
            error: format!("Failed to get recent items: {}", e),
        })
}

#[cfg(feature = "http-bridge")]
async fn handle_download_preview(
    AxumState(state): AxumState<Arc<AppState>>,
    Json(req): Json<DownloadPreviewRequest>,
) -> Result<Json<Vec<u8>>, ErrorResponse> {
    state
        .workshop_client
        .download_preview_image(&req.url)
        .await
        .map(Json)
        .map_err(|e| ErrorResponse {
            error: format!("Failed to download preview: {}", e),
        })
}

#[cfg(feature = "http-bridge")]
async fn handle_download_wallpaper(
    AxumState(state): AxumState<Arc<AppState>>,
    Json(req): Json<WorkshopIdRequest>,
) -> Result<Json<String>, ErrorResponse> {
    let steamcmd = state.steamcmd.as_ref().ok_or_else(|| ErrorResponse {
        error: "SteamCMD not available".to_string(),
    })?;

    // Check if credentials are stored
    let creds = SteamCredentials::new().map_err(|e| ErrorResponse {
        error: format!("Failed to access credentials: {}", e),
    })?;

    if !creds.has_credentials() {
        return Err(ErrorResponse {
            error: "No Steam credentials configured. Please configure your Steam credentials in Settings.".to_string(),
        });
    }

    // Retrieve credentials from keyring (including shared_secret for 2FA)
    let (username, password, shared_secret) = creds.retrieve().map_err(|e| ErrorResponse {
        error: format!("Failed to retrieve Steam credentials: {}", e),
    })?;

    // Generate 2FA code if shared_secret is configured
    let two_factor_code = if shared_secret.is_some() {
        Some(creds.generate_2fa_code().await.map_err(|e| ErrorResponse {
            error: format!("Failed to generate 2FA code: {}", e),
        })?)
    } else {
        None
    };

    let path = steamcmd
        .download_item_authenticated(
            &req.workshop_id,
            &username,
            &password,
            two_factor_code.as_deref(),
            Some(state.download_progress.clone()),
        )
        .await
        .map_err(|e| ErrorResponse {
            error: format!("Failed to download wallpaper: {}", e),
        })?;

    Ok(Json(path.to_string_lossy().to_string()))
}

#[cfg(feature = "http-bridge")]
async fn handle_is_wallpaper_downloaded(
    AxumState(state): AxumState<Arc<AppState>>,
    Json(req): Json<WorkshopIdRequest>,
) -> Result<Json<bool>, ErrorResponse> {
    let steamcmd = state.steamcmd.as_ref().ok_or_else(|| ErrorResponse {
        error: "SteamCMD not available".to_string(),
    })?;

    steamcmd
        .is_item_downloaded(&req.workshop_id)
        .await
        .map(Json)
        .map_err(|e| ErrorResponse {
            error: format!("Failed to check download status: {}", e),
        })
}

#[cfg(feature = "http-bridge")]
async fn handle_get_download_progress(
    AxumState(state): AxumState<Arc<AppState>>,
    Json(req): Json<WorkshopIdRequest>,
) -> Result<Json<Option<crate::steam::DownloadProgress>>, ErrorResponse> {
    let progress_map = state.download_progress.read().await;
    let progress = progress_map.get(&req.workshop_id).cloned();
    Ok(Json(progress))
}

#[cfg(feature = "http-bridge")]
async fn handle_list_downloaded_wallpapers(
    AxumState(state): AxumState<Arc<AppState>>,
) -> Result<Json<Vec<String>>, ErrorResponse> {
    let steamcmd = state.steamcmd.as_ref().ok_or_else(|| ErrorResponse {
        error: "SteamCMD not available".to_string(),
    })?;

    steamcmd
        .list_downloaded_items()
        .await
        .map(Json)
        .map_err(|e| ErrorResponse {
            error: format!("Failed to list downloaded items: {}", e),
        })
}

#[cfg(feature = "http-bridge")]
async fn handle_get_wallpaper_path(
    AxumState(state): AxumState<Arc<AppState>>,
    Json(req): Json<WorkshopIdRequest>,
) -> Result<Json<String>, ErrorResponse> {
    let steamcmd = state.steamcmd.as_ref().ok_or_else(|| ErrorResponse {
        error: "SteamCMD not available".to_string(),
    })?;

    let path = steamcmd
        .get_item_path(&req.workshop_id)
        .await
        .map_err(|e| ErrorResponse {
            error: format!("Failed to get wallpaper path: {}", e),
        })?;

    Ok(Json(path.to_string_lossy().to_string()))
}

#[cfg(feature = "http-bridge")]
async fn handle_store_steam_credentials(
    Json(req): Json<SteamCredentialsRequest>,
) -> Result<Json<()>, ErrorResponse> {
    let creds = SteamCredentials::new().map_err(|e| ErrorResponse {
        error: format!("Failed to access system keyring: {}", e),
    })?;

    creds
        .store(&req.username, &req.password, req.shared_secret.as_deref())
        .map_err(|e| ErrorResponse {
            error: format!("Failed to store Steam credentials: {}", e),
        })?;

    Ok(Json(()))
}

#[cfg(feature = "http-bridge")]
async fn handle_has_steam_credentials() -> Result<Json<bool>, ErrorResponse> {
    let creds = SteamCredentials::new().map_err(|e| ErrorResponse {
        error: format!("Failed to access system keyring: {}", e),
    })?;

    Ok(Json(creds.has_credentials()))
}

#[cfg(feature = "http-bridge")]
async fn handle_delete_steam_credentials() -> Result<Json<()>, ErrorResponse> {
    let creds = SteamCredentials::new().map_err(|e| ErrorResponse {
        error: format!("Failed to access system keyring: {}", e),
    })?;

    creds.delete().map_err(|e| ErrorResponse {
        error: format!("Failed to delete Steam credentials: {}", e),
    })?;

    Ok(Json(()))
}

#[cfg(feature = "http-bridge")]
async fn handle_start_wallpaper(
    AxumState(state): AxumState<Arc<AppState>>,
    Json(req): Json<WallpaperPathRequest>,
) -> Result<Json<()>, ErrorResponse> {
    state
        .wallpaper_manager
        .start_wallpaper(&req.wallpaper_path)
        .map(Json)
        .map_err(|e| ErrorResponse {
            error: format!("Failed to start wallpaper: {}", e),
        })
}

#[cfg(feature = "http-bridge")]
async fn handle_stop_wallpaper(
    AxumState(state): AxumState<Arc<AppState>>,
) -> Result<Json<()>, ErrorResponse> {
    state
        .wallpaper_manager
        .stop_wallpaper()
        .map(Json)
        .map_err(|e| ErrorResponse {
            error: format!("Failed to stop wallpaper: {}", e),
        })
}

#[cfg(feature = "http-bridge")]
async fn handle_pause_wallpaper(
    AxumState(state): AxumState<Arc<AppState>>,
) -> Result<Json<()>, ErrorResponse> {
    state
        .wallpaper_manager
        .pause_wallpaper()
        .map(Json)
        .map_err(|e| ErrorResponse {
            error: format!("Failed to pause wallpaper: {}", e),
        })
}

#[cfg(feature = "http-bridge")]
async fn handle_resume_wallpaper(
    AxumState(state): AxumState<Arc<AppState>>,
) -> Result<Json<()>, ErrorResponse> {
    state
        .wallpaper_manager
        .resume_wallpaper()
        .map(Json)
        .map_err(|e| ErrorResponse {
            error: format!("Failed to resume wallpaper: {}", e),
        })
}

#[cfg(feature = "http-bridge")]
async fn handle_is_wallpaper_running(
    AxumState(state): AxumState<Arc<AppState>>,
) -> Result<Json<bool>, ErrorResponse> {
    Ok(Json(state.wallpaper_manager.is_running()))
}

#[cfg(feature = "http-bridge")]
async fn handle_get_current_wallpaper(
    AxumState(state): AxumState<Arc<AppState>>,
) -> Result<Json<Option<String>>, ErrorResponse> {
    Ok(Json(state.wallpaper_manager.get_current_wallpaper()))
}

#[cfg(feature = "http-bridge")]
async fn handle_detect_running_wallpaper(
    AxumState(state): AxumState<Arc<AppState>>,
) -> Result<Json<Option<String>>, ErrorResponse> {
    state
        .wallpaper_manager
        .detect_running_wallpaper()
        .map(Json)
        .map_err(|e| ErrorResponse {
            error: format!("Failed to detect running wallpaper: {}", e),
        })
}

#[cfg(feature = "http-bridge")]
async fn handle_update_wallpaper_config(
    AxumState(state): AxumState<Arc<AppState>>,
    Json(config): Json<crate::wallpaper::WallpaperConfig>,
) -> Result<Json<bool>, ErrorResponse> {
    state
        .wallpaper_manager
        .update_config(config)
        .map(Json)
        .map_err(|e| ErrorResponse {
            error: format!("Failed to update config: {}", e),
        })
}

#[cfg(feature = "http-bridge")]
async fn handle_get_wallpaper_config(
    AxumState(state): AxumState<Arc<AppState>>,
) -> Result<Json<crate::wallpaper::WallpaperConfig>, ErrorResponse> {
    Ok(Json(state.wallpaper_manager.get_config()))
}

#[cfg(feature = "http-bridge")]
async fn handle_start_preview(
    AxumState(state): AxumState<Arc<AppState>>,
    Json(req): Json<WallpaperPathRequest>,
) -> Result<Json<()>, ErrorResponse> {
    state
        .wallpaper_manager
        .start_preview(&req.wallpaper_path)
        .map(Json)
        .map_err(|e| ErrorResponse {
            error: format!("Failed to start preview: {}", e),
        })
}

#[cfg(feature = "http-bridge")]
async fn handle_stop_preview(
    AxumState(state): AxumState<Arc<AppState>>,
) -> Result<Json<()>, ErrorResponse> {
    state
        .wallpaper_manager
        .stop_preview()
        .map(Json)
        .map_err(|e| ErrorResponse {
            error: format!("Failed to stop preview: {}", e),
        })
}

#[cfg(feature = "http-bridge")]
async fn handle_is_preview_running(
    AxumState(state): AxumState<Arc<AppState>>,
) -> Result<Json<bool>, ErrorResponse> {
    Ok(Json(state.wallpaper_manager.is_preview_running()))
}

#[cfg(feature = "http-bridge")]
async fn handle_add_to_library(
    AxumState(state): AxumState<Arc<AppState>>,
    Json(req): Json<AddToLibraryRequest>,
) -> Result<Json<i64>, ErrorResponse> {
    state
        .db
        .add_wallpaper(req.wallpaper)
        .await
        .map(Json)
        .map_err(|e| ErrorResponse {
            error: format!("Failed to add to library: {}", e),
        })
}

#[cfg(feature = "http-bridge")]
async fn handle_get_library_wallpaper(
    AxumState(state): AxumState<Arc<AppState>>,
    Json(req): Json<LibraryIdRequest>,
) -> Result<Json<Option<crate::library::Wallpaper>>, ErrorResponse> {
    state
        .db
        .get_wallpaper(req.id)
        .await
        .map(Json)
        .map_err(|e| ErrorResponse {
            error: format!("Failed to get wallpaper: {}", e),
        })
}

#[cfg(feature = "http-bridge")]
async fn handle_list_library(
    AxumState(state): AxumState<Arc<AppState>>,
    Json(filter): Json<crate::library::WallpaperFilter>,
) -> Result<Json<Vec<crate::library::Wallpaper>>, ErrorResponse> {
    state
        .db
        .list_wallpapers(filter)
        .await
        .map(|mut wallpapers| {
            crate::library::models::attach_native_paths(&mut wallpapers);
            Json(wallpapers)
        })
        .map_err(|e| ErrorResponse {
            error: format!("Failed to list library: {}", e),
        })
}

#[cfg(feature = "http-bridge")]
async fn handle_toggle_favorite(
    AxumState(state): AxumState<Arc<AppState>>,
    Json(req): Json<LibraryIdRequest>,
) -> Result<Json<bool>, ErrorResponse> {
    state
        .db
        .toggle_favorite(req.id)
        .await
        .map(Json)
        .map_err(|e| ErrorResponse {
            error: format!("Failed to toggle favorite: {}", e),
        })
}

#[cfg(feature = "http-bridge")]
async fn handle_delete_from_library(
    AxumState(state): AxumState<Arc<AppState>>,
    Json(req): Json<LibraryIdRequest>,
) -> Result<Json<()>, ErrorResponse> {
    state
        .db
        .delete_wallpaper(req.id)
        .await
        .map(Json)
        .map_err(|e| ErrorResponse {
            error: format!("Failed to delete wallpaper: {}", e),
        })
}

#[cfg(feature = "http-bridge")]
async fn handle_create_collection(
    AxumState(state): AxumState<Arc<AppState>>,
    Json(req): Json<CollectionNameRequest>,
) -> Result<Json<i64>, ErrorResponse> {
    state
        .db
        .create_collection(&req.name)
        .await
        .map(Json)
        .map_err(|e| ErrorResponse {
            error: format!("Failed to create collection: {}", e),
        })
}

#[cfg(feature = "http-bridge")]
async fn handle_list_collections(
    AxumState(state): AxumState<Arc<AppState>>,
) -> Result<Json<Vec<crate::library::Collection>>, ErrorResponse> {
    state
        .db
        .list_collections()
        .await
        .map(Json)
        .map_err(|e| ErrorResponse {
            error: format!("Failed to list collections: {}", e),
        })
}

#[cfg(feature = "http-bridge")]
async fn handle_delete_collection(
    AxumState(state): AxumState<Arc<AppState>>,
    Json(req): Json<LibraryIdRequest>,
) -> Result<Json<()>, ErrorResponse> {
    state
        .db
        .delete_collection(req.id)
        .await
        .map(Json)
        .map_err(|e| ErrorResponse {
            error: format!("Failed to delete collection: {}", e),
        })
}

#[cfg(feature = "http-bridge")]
async fn handle_add_to_collection(
    AxumState(state): AxumState<Arc<AppState>>,
    Json(req): Json<AddToCollectionRequest>,
) -> Result<Json<()>, ErrorResponse> {
    state
        .db
        .add_to_collection(req.collection_id, req.wallpaper_id)
        .await
        .map(Json)
        .map_err(|e| ErrorResponse {
            error: format!("Failed to add to collection: {}", e),
        })
}

#[cfg(feature = "http-bridge")]
async fn handle_get_library_stats(
    AxumState(state): AxumState<Arc<AppState>>,
) -> Result<Json<crate::library::LibraryStats>, ErrorResponse> {
    state
        .db
        .get_stats()
        .await
        .map(Json)
        .map_err(|e| ErrorResponse {
            error: format!("Failed to get stats: {}", e),
        })
}

#[cfg(feature = "http-bridge")]
async fn handle_install_service(
    Json(req): Json<InstallServiceRequest>,
) -> Result<Json<()>, ErrorResponse> {
    crate::system::SystemService::install_service(&req.executable_path)
        .map(Json)
        .map_err(|e| ErrorResponse {
            error: format!("Failed to install service: {}", e),
        })
}

#[cfg(feature = "http-bridge")]
async fn handle_enable_service() -> Result<Json<()>, ErrorResponse> {
    crate::system::SystemService::enable_service()
        .map(Json)
        .map_err(|e| ErrorResponse {
            error: format!("Failed to enable service: {}", e),
        })
}

#[cfg(feature = "http-bridge")]
async fn handle_disable_service() -> Result<Json<()>, ErrorResponse> {
    crate::system::SystemService::disable_service()
        .map(Json)
        .map_err(|e| ErrorResponse {
            error: format!("Failed to disable service: {}", e),
        })
}

#[cfg(feature = "http-bridge")]
async fn handle_get_service_status() -> Result<Json<crate::system::ServiceStatus>, ErrorResponse> {
    Ok(Json(crate::system::SystemService::get_service_status()))
}

#[cfg(feature = "http-bridge")]
async fn handle_check_steam_installation() -> Result<Json<bool>, ErrorResponse> {
    let auth = crate::steam::SteamAuth::new();
    Ok(Json(auth.is_steam_installed()))
}

#[cfg(feature = "http-bridge")]
async fn handle_check_steamcmd_installation() -> Result<Json<bool>, ErrorResponse> {
    let auth = crate::steam::SteamAuth::new();
    Ok(Json(auth.is_steamcmd_available()))
}

#[cfg(feature = "http-bridge")]
async fn handle_get_wallpiper_status(
) -> Result<Json<crate::wallpaper::wallpiper::WallpiperStatus>, ErrorResponse> {
    tokio::task::spawn_blocking(crate::wallpaper::wallpiper::check_prerequisites)
        .await
        .map(Json)
        .map_err(|e| ErrorResponse {
            error: format!("wallpiper check task failed: {}", e),
        })
}

// Create the HTTP router
#[cfg(feature = "http-bridge")]
pub fn create_router(state: Arc<AppState>) -> Router {
    let cors = CorsLayer::new()
        .allow_origin([
            HeaderValue::from_static("http://localhost:1420"),
            HeaderValue::from_static("http://127.0.0.1:1420"),
        ])
        .allow_methods(Any)
        .allow_headers(Any);

    Router::new()
        // Workshop API
        .route("/api/search_workshop", post(handle_search_workshop))
        .route(
            "/api/get_workshop_details",
            post(handle_get_workshop_details),
        )
        .route(
            "/api/get_popular_workshop",
            post(handle_get_popular_workshop),
        )
        .route("/api/get_recent_workshop", post(handle_get_recent_workshop))
        .route("/api/download_preview_image", post(handle_download_preview))
        // Downloads
        .route("/api/download_wallpaper", post(handle_download_wallpaper))
        .route(
            "/api/get_download_progress",
            post(handle_get_download_progress),
        )
        .route(
            "/api/is_wallpaper_downloaded",
            post(handle_is_wallpaper_downloaded),
        )
        .route(
            "/api/list_downloaded_wallpapers",
            post(handle_list_downloaded_wallpapers),
        )
        .route("/api/get_wallpaper_path", post(handle_get_wallpaper_path))
        // Steam Credentials
        .route(
            "/api/store_steam_credentials",
            post(handle_store_steam_credentials),
        )
        .route(
            "/api/has_steam_credentials",
            post(handle_has_steam_credentials),
        )
        .route(
            "/api/delete_steam_credentials",
            post(handle_delete_steam_credentials),
        )
        // Wallpaper Manager
        .route("/api/start_wallpaper", post(handle_start_wallpaper))
        .route("/api/stop_wallpaper", post(handle_stop_wallpaper))
        .route("/api/pause_wallpaper", post(handle_pause_wallpaper))
        .route("/api/resume_wallpaper", post(handle_resume_wallpaper))
        .route(
            "/api/is_wallpaper_running",
            post(handle_is_wallpaper_running),
        )
        .route(
            "/api/get_current_wallpaper",
            post(handle_get_current_wallpaper),
        )
        .route(
            "/api/detect_running_wallpaper",
            post(handle_detect_running_wallpaper),
        )
        .route(
            "/api/update_wallpaper_config",
            post(handle_update_wallpaper_config),
        )
        .route(
            "/api/get_wallpaper_config",
            post(handle_get_wallpaper_config),
        )
        // Preview
        .route("/api/start_preview", post(handle_start_preview))
        .route("/api/stop_preview", post(handle_stop_preview))
        .route("/api/is_preview_running", post(handle_is_preview_running))
        // Library
        .route("/api/add_to_library", post(handle_add_to_library))
        .route(
            "/api/get_library_wallpaper",
            post(handle_get_library_wallpaper),
        )
        .route("/api/list_library", post(handle_list_library))
        .route("/api/toggle_favorite", post(handle_toggle_favorite))
        .route("/api/delete_from_library", post(handle_delete_from_library))
        .route("/api/create_collection", post(handle_create_collection))
        .route("/api/list_collections", post(handle_list_collections))
        .route("/api/delete_collection", post(handle_delete_collection))
        .route("/api/add_to_collection", post(handle_add_to_collection))
        .route("/api/get_library_stats", post(handle_get_library_stats))
        // System Service
        .route("/api/install_service", post(handle_install_service))
        .route("/api/enable_service", post(handle_enable_service))
        .route("/api/disable_service", post(handle_disable_service))
        .route("/api/get_service_status", post(handle_get_service_status))
        // Steam Auth
        .route(
            "/api/check_steam_installation",
            post(handle_check_steam_installation),
        )
        .route(
            "/api/check_steamcmd_installation",
            post(handle_check_steamcmd_installation),
        )
        // Renderer diagnostics
        .route(
            "/api/get_wallpiper_status",
            post(handle_get_wallpiper_status),
        )
        .layer(cors)
        .with_state(state)
}

// Start the HTTP server
#[cfg(feature = "http-bridge")]
pub async fn start_server(state: Arc<AppState>) -> Result<(), Box<dyn std::error::Error>> {
    let app = create_router(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:3030").await?;

    log::info!("🌉 HTTP Bridge server listening on http://127.0.0.1:3030");
    log::info!("   Browser can now access Tauri backend via HTTP!");

    axum::serve(listener, app).await?;
    Ok(())
}
