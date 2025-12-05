mod library;
mod logging;
mod steam;
mod system;
mod wallpaper;

#[cfg(feature = "http-bridge")]
mod http_bridge;

use library::{Collection, LibraryDatabase, LibraryStats, NewWallpaper, Wallpaper, WallpaperFilter};
use steam::{AuthStatusInfo, SearchParams, SortType, SteamAuth, SteamSession, WorkshopClient, WorkshopItem};
use std::collections::HashMap;
use std::sync::Arc;
use system::{get_gtk_theme_colors, GtkThemeColors, ServiceStatus, SystemService, TrayManager};
use tauri::{Manager, State};
use tokio::sync::RwLock;
use wallpaper::{WallpaperConfig, WallpaperManager};
use serde::{Deserialize, Serialize};

// Download progress tracking
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadProgress {
    pub workshop_id: String,
    pub status: DownloadStatus,
    pub message: Option<String>,
    pub bytes_downloaded: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum DownloadStatus {
    Pending,
    Connecting,
    Downloading,
    Complete,
    Failed,
}

// Application state
#[derive(Clone)]
pub struct AppState {
    workshop_client: Arc<WorkshopClient>,
    steam_session: Arc<SteamSession>,
    wallpaper_manager: Arc<WallpaperManager>,
    db: Arc<LibraryDatabase>,
    download_progress: Arc<RwLock<HashMap<String, DownloadProgress>>>,
}

// Initialize logging with our buffered logger
fn init_logging() {
    logging::BufferedLogger::init();
}

// ============================================================================
// Workshop API Commands
// ============================================================================

#[tauri::command]
async fn search_workshop(
    query: Option<String>,
    page: u32,
    per_page: u32,
    tags: Vec<String>,
    sort_by: Option<String>,
    state: State<'_, AppState>,
) -> Result<Vec<WorkshopItem>, String> {
    log::info!("search_workshop called: query={:?}, page={}, per_page={}, tags={:?}, sort_by={:?}", query, page, per_page, tags, sort_by);

    // Parse sort_by string to SortType
    let sort_type = match sort_by.as_deref() {
        Some("recent") => SortType::RankedByPublicationDate,
        Some("trending") => SortType::RankedByTrend,
        _ => SortType::RankedByVote, // Default to most subscribed
    };

    let params = SearchParams {
        query,
        page,
        per_page,
        tags,
        sort_by: sort_type,
    };

    // Search for items
    let items = state
        .workshop_client
        .search_items(params)
        .await
        .map_err(|e| {
            log::error!("search_workshop failed: {}", e);
            format!("Failed to search workshop: {}", e)
        })?;

    // Enrich with creator display names
    let enriched_items = state
        .workshop_client
        .enrich_with_creator_names(items)
        .await
        .map_err(|e| {
            log::error!("Failed to enrich creator names: {}", e);
            format!("Failed to enrich creator names: {}", e)
        })?;

    log::info!("search_workshop returned {} items", enriched_items.len());
    for (i, item) in enriched_items.iter().take(3).enumerate() {
        log::info!("  Item {}: {} by {} (ID: {})", i + 1, item.title, item.creator, item.publishedfileid);
    }

    Ok(enriched_items)
}

#[tauri::command]
async fn get_workshop_details(
    workshop_ids: Vec<String>,
    state: State<'_, AppState>,
) -> Result<Vec<WorkshopItem>, String> {
    let items = state
        .workshop_client
        .get_item_details(&workshop_ids)
        .await
        .map_err(|e| format!("Failed to get workshop details: {}", e))?;

    // Enrich with creator display names
    state
        .workshop_client
        .enrich_with_creator_names(items)
        .await
        .map_err(|e| format!("Failed to enrich creator names: {}", e))
}

#[tauri::command]
async fn get_popular_workshop(
    count: u32,
    sort_by: Option<String>,
    state: State<'_, AppState>,
) -> Result<Vec<WorkshopItem>, String> {
    log::info!("get_popular_workshop called: count={}, sort_by={:?}", count, sort_by);

    // Parse sort_by string to SortType
    let sort_type = match sort_by.as_deref() {
        Some("recent") => SortType::RankedByPublicationDate,
        Some("trending") => SortType::RankedByTrend,
        _ => SortType::RankedByVote, // Default to most subscribed
    };

    let params = SearchParams {
        query: None,
        page: 1,
        per_page: count,
        tags: Vec::new(),
        sort_by: sort_type,
    };

    let result = state
        .workshop_client
        .search_items(params)
        .await
        .map_err(|e| {
            log::error!("get_popular_workshop failed: {}", e);
            format!("Failed to get popular items: {}", e)
        });

    if let Ok(ref items) = result {
        log::info!("get_popular_workshop returned {} items", items.len());
        for (i, item) in items.iter().take(3).enumerate() {
            log::info!("  Item {}: {} (ID: {})", i + 1, item.title, item.publishedfileid);
        }
    }

    result
}

#[tauri::command]
async fn get_recent_workshop(
    count: u32,
    state: State<'_, AppState>,
) -> Result<Vec<WorkshopItem>, String> {
    state
        .workshop_client
        .get_recent_items(count)
        .await
        .map_err(|e| format!("Failed to get recent items: {}", e))
}

#[tauri::command]
async fn unsubscribe_from_workshop(
    workshop_id: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    log::info!("unsubscribe_from_workshop called: workshop_id={}", workshop_id);

    state
        .workshop_client
        .unsubscribe_from_workshop(&workshop_id)
        .await
        .map_err(|e| {
            log::error!("unsubscribe_from_workshop failed: {}", e);
            format!("Failed to unsubscribe: {}", e)
        })?;

    log::info!("Successfully unsubscribed from workshop item: {}", workshop_id);
    Ok(())
}

#[tauri::command]
async fn download_preview_image(
    url: String,
    state: State<'_, AppState>,
) -> Result<Vec<u8>, String> {
    state
        .workshop_client
        .download_preview_image(&url)
        .await
        .map_err(|e| format!("Failed to download preview: {}", e))
}

// ============================================================================
// Download Commands
// ============================================================================

#[tauri::command]
async fn download_wallpaper(
    workshop_id: String,
    state: State<'_, AppState>,
) -> Result<String, String> {
    log::info!("download_wallpaper called: workshop_id={}", workshop_id);

    // Check if we have stored credentials (authentication happens during download for podman backend)
    if !state.steam_session.has_stored_credentials().await {
        log::error!("No Steam credentials configured");
        return Err("No Steam credentials configured. Please configure your Steam credentials in Settings.".to_string());
    }

    // Set initial progress state
    {
        let mut progress = state.download_progress.write().await;
        progress.insert(workshop_id.clone(), DownloadProgress {
            workshop_id: workshop_id.clone(),
            status: DownloadStatus::Connecting,
            message: Some("Connecting to Steam...".to_string()),
            bytes_downloaded: None,
        });
    }

    log::info!("Downloading workshop item: {}", workshop_id);

    // Update to downloading status
    {
        let mut progress = state.download_progress.write().await;
        if let Some(p) = progress.get_mut(&workshop_id) {
            p.status = DownloadStatus::Downloading;
            p.message = Some("Downloading...".to_string());
        }
    }

    let result = state
        .steam_session
        .download_workshop_item(&workshop_id)
        .await;

    match result {
        Ok(path) => {
            log::info!("Download successful: {:?}", path);
            // Update progress to complete
            {
                let mut progress = state.download_progress.write().await;
                if let Some(p) = progress.get_mut(&workshop_id) {
                    p.status = DownloadStatus::Complete;
                    p.message = Some("Download complete".to_string());
                }
            }
            Ok(path.to_string_lossy().to_string())
        }
        Err(e) => {
            log::error!("download_workshop_item failed: {}", e);
            // Update progress to failed
            {
                let mut progress = state.download_progress.write().await;
                if let Some(p) = progress.get_mut(&workshop_id) {
                    p.status = DownloadStatus::Failed;
                    p.message = Some(e.to_string());
                }
            }
            Err(format!("Failed to download wallpaper: {}", e))
        }
    }
}

#[tauri::command]
async fn get_download_progress(
    workshop_id: String,
    state: State<'_, AppState>,
) -> Result<Option<DownloadProgress>, String> {
    let progress = state.download_progress.read().await;
    Ok(progress.get(&workshop_id).cloned())
}

#[tauri::command]
async fn is_wallpaper_downloaded(
    workshop_id: String,
    state: State<'_, AppState>,
) -> Result<bool, String> {
    state
        .steam_session
        .is_item_downloaded(&workshop_id)
        .await
        .map_err(|e| format!("Failed to check download status: {}", e))
}

#[tauri::command]
async fn list_downloaded_wallpapers(state: State<'_, AppState>) -> Result<Vec<String>, String> {
    state
        .steam_session
        .list_downloaded_items()
        .await
        .map_err(|e| format!("Failed to list downloaded items: {}", e))
}

#[tauri::command]
async fn get_wallpaper_path(
    workshop_id: String,
    state: State<'_, AppState>,
) -> Result<String, String> {
    log::info!("get_wallpaper_path called for workshop_id: {}", workshop_id);

    let path = state
        .steam_session
        .get_item_path(&workshop_id)
        .await
        .map_err(|e| {
            log::error!("get_wallpaper_path failed for {}: {}", workshop_id, e);
            format!("Failed to get wallpaper path: {}", e)
        })?;

    let path_str = path.to_string_lossy().to_string();
    log::info!("get_wallpaper_path returning: {}", path_str);
    Ok(path_str)
}

// ============================================================================
// Steam Credentials & Auth Commands
// ============================================================================

#[tauri::command]
async fn store_steam_credentials(
    username: String,
    password: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    log::info!("store_steam_credentials called for username: {}", username);

    state
        .steam_session
        .store_credentials(&username, &password)
        .await
        .map_err(|e| {
            log::error!("Failed to store credentials: {}", e);
            format!("Failed to store Steam credentials: {}", e)
        })?;

    log::info!("Steam credentials stored successfully");
    Ok(())
}

#[tauri::command]
async fn has_steam_credentials(state: State<'_, AppState>) -> Result<bool, String> {
    Ok(state.steam_session.has_stored_credentials().await)
}

#[tauri::command]
async fn delete_steam_credentials(state: State<'_, AppState>) -> Result<(), String> {
    log::info!("delete_steam_credentials called");

    state
        .steam_session
        .delete_credentials()
        .await
        .map_err(|e| {
            log::error!("Failed to delete credentials: {}", e);
            format!("Failed to delete Steam credentials: {}", e)
        })?;

    log::info!("Steam credentials deleted successfully");
    Ok(())
}

#[tauri::command]
async fn authenticate_steam(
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
        .map_err(|e| {
            log::error!("Authentication failed: {}", e);
            format!("Authentication failed: {}", e)
        })?;

    log::info!("Steam authentication successful");
    Ok(())
}

#[tauri::command]
async fn get_steam_auth_status(state: State<'_, AppState>) -> Result<AuthStatusInfo, String> {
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
async fn retry_steam_auth(state: State<'_, AppState>) -> Result<(), String> {
    log::info!("retry_steam_auth called");

    state
        .steam_session
        .retry_authentication()
        .await
        .map_err(|e| {
            log::error!("Retry authentication failed: {}", e);
            format!("Retry authentication failed: {}", e)
        })?;

    log::info!("Retry authentication successful");
    Ok(())
}

#[tauri::command]
async fn disconnect_steam(state: State<'_, AppState>) -> Result<(), String> {
    log::info!("disconnect_steam called");

    state
        .steam_session
        .disconnect()
        .await
        .map_err(|e| {
            log::error!("Disconnect failed: {}", e);
            format!("Disconnect failed: {}", e)
        })?;

    log::info!("Steam session disconnected");
    Ok(())
}

// ============================================================================
// Wallpaper Manager Commands
// ============================================================================

#[tauri::command]
async fn start_wallpaper(
    wallpaper_path: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    log::info!("start_wallpaper called with path: '{}'", wallpaper_path);

    // Validate the path is not empty
    if wallpaper_path.is_empty() {
        log::error!("start_wallpaper called with empty path!");
        return Err("Wallpaper path cannot be empty".to_string());
    }

    // Save the wallpaper path so the service can use it on restart
    SystemService::save_current_wallpaper(&wallpaper_path)
        .map_err(|e| format!("Failed to save wallpaper config: {}", e))?;

    state
        .wallpaper_manager
        .start_wallpaper(&wallpaper_path)
        .map_err(|e| format!("Failed to start wallpaper: {}", e))
}

#[tauri::command]
async fn stop_wallpaper(state: State<'_, AppState>) -> Result<(), String> {
    state
        .wallpaper_manager
        .stop_wallpaper()
        .map_err(|e| format!("Failed to stop wallpaper: {}", e))
}

#[tauri::command]
async fn pause_wallpaper(state: State<'_, AppState>) -> Result<(), String> {
    state
        .wallpaper_manager
        .pause_wallpaper()
        .map_err(|e| format!("Failed to pause wallpaper: {}", e))
}

#[tauri::command]
async fn resume_wallpaper(state: State<'_, AppState>) -> Result<(), String> {
    state
        .wallpaper_manager
        .resume_wallpaper()
        .map_err(|e| format!("Failed to resume wallpaper: {}", e))
}

#[tauri::command]
async fn is_wallpaper_running(state: State<'_, AppState>) -> Result<bool, String> {
    Ok(state.wallpaper_manager.is_running())
}

#[tauri::command]
async fn get_current_wallpaper(state: State<'_, AppState>) -> Result<Option<String>, String> {
    Ok(state.wallpaper_manager.get_current_wallpaper())
}

#[tauri::command]
async fn detect_running_wallpaper(state: State<'_, AppState>) -> Result<Option<String>, String> {
    state
        .wallpaper_manager
        .detect_running_wallpaper()
        .map_err(|e| format!("Failed to detect running wallpaper: {}", e))
}

#[tauri::command]
async fn update_wallpaper_config(
    config: WallpaperConfig,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state.wallpaper_manager.update_config(config);
    Ok(())
}

#[tauri::command]
async fn get_wallpaper_config(state: State<'_, AppState>) -> Result<WallpaperConfig, String> {
    Ok(state.wallpaper_manager.get_config())
}

// ============================================================================
// Preview Commands
// ============================================================================

#[tauri::command]
async fn start_preview(
    wallpaper_path: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state
        .wallpaper_manager
        .start_preview(&wallpaper_path)
        .map_err(|e| format!("Failed to start preview: {}", e))
}

#[tauri::command]
async fn stop_preview(state: State<'_, AppState>) -> Result<(), String> {
    state
        .wallpaper_manager
        .stop_preview()
        .map_err(|e| format!("Failed to stop preview: {}", e))
}

#[tauri::command]
async fn is_preview_running(state: State<'_, AppState>) -> Result<bool, String> {
    Ok(state.wallpaper_manager.is_preview_running())
}

// ============================================================================
// Library Database Commands
// ============================================================================

#[tauri::command]
async fn refresh_library_author_names(
    state: State<'_, AppState>,
) -> Result<u32, String> {
    log::info!("refresh_library_author_names called");

    // Get all workshop IDs from the library
    let workshop_ids = state
        .db
        .get_all_workshop_ids()
        .await
        .map_err(|e| format!("Failed to get workshop IDs: {}", e))?;

    if workshop_ids.is_empty() {
        log::info!("No wallpapers in library to refresh");
        return Ok(0);
    }

    log::info!("Refreshing author names for {} wallpapers", workshop_ids.len());

    // Fetch workshop details with enriched creator names
    let details = state
        .workshop_client
        .get_item_details(&workshop_ids)
        .await
        .map_err(|e| format!("Failed to get workshop details: {}", e))?;

    // Enrich with creator display names
    let enriched_details = state
        .workshop_client
        .enrich_with_creator_names(details)
        .await
        .map_err(|e| format!("Failed to enrich creator names: {}", e))?;

    // Update each wallpaper's author in the database
    let mut updated = 0;
    for item in enriched_details {
        match state.db.update_author(&item.publishedfileid, &item.creator).await {
            Ok(_) => {
                log::info!("Updated author for {} to {}", item.publishedfileid, item.creator);
                updated += 1;
            }
            Err(e) => {
                log::error!("Failed to update author for {}: {}", item.publishedfileid, e);
            }
        }
    }

    log::info!("Successfully updated {} author names", updated);
    Ok(updated)
}

#[tauri::command]
async fn add_to_library(
    wallpaper: NewWallpaper,
    state: State<'_, AppState>,
) -> Result<i64, String> {
    state
        .db
        .add_wallpaper(wallpaper)
        .await
        .map_err(|e| format!("Failed to add to library: {}", e))
}

#[tauri::command]
async fn get_library_wallpaper(id: i64, state: State<'_, AppState>) -> Result<Option<Wallpaper>, String> {
    state
        .db
        .get_wallpaper(id)
        .await
        .map_err(|e| format!("Failed to get wallpaper: {}", e))
}

#[tauri::command]
async fn list_library(
    filter: WallpaperFilter,
    state: State<'_, AppState>,
) -> Result<Vec<Wallpaper>, String> {
    state
        .db
        .list_wallpapers(filter)
        .await
        .map_err(|e| format!("Failed to list library: {}", e))
}

#[tauri::command]
async fn toggle_favorite(id: i64, state: State<'_, AppState>) -> Result<bool, String> {
    state
        .db
        .toggle_favorite(id)
        .await
        .map_err(|e| format!("Failed to toggle favorite: {}", e))
}

#[tauri::command]
async fn delete_from_library(id: i64, state: State<'_, AppState>) -> Result<(), String> {
    state
        .db
        .delete_wallpaper(id)
        .await
        .map_err(|e| format!("Failed to delete wallpaper: {}", e))
}

#[tauri::command]
async fn create_collection(name: String, state: State<'_, AppState>) -> Result<i64, String> {
    state
        .db
        .create_collection(&name)
        .await
        .map_err(|e| format!("Failed to create collection: {}", e))
}

#[tauri::command]
async fn list_collections(state: State<'_, AppState>) -> Result<Vec<Collection>, String> {
    state
        .db
        .list_collections()
        .await
        .map_err(|e| format!("Failed to list collections: {}", e))
}

#[tauri::command]
async fn delete_collection(id: i64, state: State<'_, AppState>) -> Result<(), String> {
    state
        .db
        .delete_collection(id)
        .await
        .map_err(|e| format!("Failed to delete collection: {}", e))
}

#[tauri::command]
async fn add_to_collection(
    collection_id: i64,
    wallpaper_id: i64,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state
        .db
        .add_to_collection(collection_id, wallpaper_id)
        .await
        .map_err(|e| format!("Failed to add to collection: {}", e))
}

#[tauri::command]
async fn get_library_stats(state: State<'_, AppState>) -> Result<LibraryStats, String> {
    state
        .db
        .get_stats()
        .await
        .map_err(|e| format!("Failed to get stats: {}", e))
}

// ============================================================================
// System Service Commands
// ============================================================================

#[tauri::command]
async fn install_service(state: State<'_, AppState>) -> Result<(), String> {
    // Get the linux-wallpaperengine path from the wallpaper manager
    let lwe_path = state.wallpaper_manager.get_linux_wallpaperengine_path();
    SystemService::install_service(&lwe_path)
        .map_err(|e| format!("Failed to install service: {}", e))
}

#[tauri::command]
async fn enable_service() -> Result<(), String> {
    SystemService::enable_service()
        .map_err(|e| format!("Failed to enable service: {}", e))
}

#[tauri::command]
async fn disable_service() -> Result<(), String> {
    SystemService::disable_service()
        .map_err(|e| format!("Failed to disable service: {}", e))
}

#[tauri::command]
async fn start_service() -> Result<(), String> {
    SystemService::start_service()
        .map_err(|e| format!("Failed to start service: {}", e))
}

#[tauri::command]
async fn stop_service() -> Result<(), String> {
    SystemService::stop_service()
        .map_err(|e| format!("Failed to stop service: {}", e))
}

#[tauri::command]
async fn get_service_status() -> Result<ServiceStatus, String> {
    Ok(SystemService::get_service_status())
}

// ============================================================================
// Steam Auth Commands
// ============================================================================

#[tauri::command]
async fn check_steam_installation() -> Result<bool, String> {
    let auth = SteamAuth::new();
    Ok(auth.is_steam_installed())
}

#[tauri::command]
async fn check_steamcmd_installation() -> Result<bool, String> {
    let auth = SteamAuth::new();
    Ok(auth.is_steamcmd_available())
}

// ============================================================================
// Theme Commands
// ============================================================================

#[tauri::command]
async fn get_theme_colors() -> Result<GtkThemeColors, String> {
    Ok(get_gtk_theme_colors())
}

// ============================================================================
// Dev Logs Commands
// ============================================================================

#[tauri::command]
async fn get_logs(count: Option<usize>) -> Result<Vec<logging::LogEntry>, String> {
    let buffer = logging::get_log_buffer();
    let total = buffer.len();
    // Use info level so it always appears
    log::info!("get_logs called: count={:?}, buffer has {} entries", count, total);
    let logs = match count {
        Some(n) => buffer.get_recent(n),
        None => buffer.get_all(),
    };
    log::info!("get_logs returning {} entries", logs.len());
    Ok(logs)
}

#[tauri::command]
async fn get_logs_since(since_timestamp: String) -> Result<Vec<logging::LogEntry>, String> {
    let buffer = logging::get_log_buffer();
    Ok(buffer.get_since(&since_timestamp))
}

#[tauri::command]
async fn clear_logs() -> Result<(), String> {
    let buffer = logging::get_log_buffer();
    buffer.clear();
    Ok(())
}

#[tauri::command]
async fn get_log_count() -> Result<usize, String> {
    let buffer = logging::get_log_buffer();
    Ok(buffer.len())
}

// ============================================================================
// Main Application Entry Point
// ============================================================================

// Run HTTP bridge server without Tauri window (for browser debugging)
#[cfg(all(debug_assertions, feature = "http-bridge"))]
fn run_http_bridge_only() {
    use std::sync::Arc;

    log::info!("Starting HTTP Bridge server (no Tauri window)");

    // Initialize application state
    let api_key = std::env::var("STEAM_API_KEY").ok();
    if api_key.is_none() {
        log::warn!("STEAM_API_KEY not set. Search functionality will be limited.");
    }
    let workshop_client = WorkshopClient::new(api_key);

    let wallpaper_manager = Arc::new(
        WallpaperManager::new()
            .expect("Failed to create wallpaper manager")
    );

    // Initialize database and Steam session
    let rt = tokio::runtime::Runtime::new().expect("Failed to create Tokio runtime");
    let (db, steam_session) = rt.block_on(async {
        let db = LibraryDatabase::new()
            .await
            .expect("Failed to initialize database");

        // Create and initialize Steam session
        let steam_session = SteamSession::new();
        if let Err(e) = steam_session.initialize().await {
            log::warn!("Steam session initialization failed: {}", e);
        }

        (db, steam_session)
    });

    let state = Arc::new(AppState {
        workshop_client: Arc::new(workshop_client),
        steam_session: Arc::new(steam_session),
        wallpaper_manager,
        db: Arc::new(db),
        download_progress: Arc::new(RwLock::new(HashMap::new())),
    });

    // Run HTTP bridge server
    rt.block_on(async {
        if let Err(e) = http_bridge::start_server(state).await {
            log::error!("HTTP bridge server failed: {}", e);
        }
    });
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    init_logging();

    // When http-bridge feature is enabled, run ONLY the HTTP server without Tauri window
    #[cfg(all(debug_assertions, feature = "http-bridge"))]
    {
        run_http_bridge_only();
        return;
    }

    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            // Setup system tray
            TrayManager::setup_tray(&app.handle())?;

            // Initialize application state
            // Read Steam API key from environment variable
            let api_key = std::env::var("STEAM_API_KEY").ok();
            if api_key.is_none() {
                log::warn!("STEAM_API_KEY not set. Search functionality will be limited to popular wallpapers.");
            }
            let workshop_client = WorkshopClient::new(api_key);

            let wallpaper_manager = Arc::new(
                WallpaperManager::new()
                    .map_err(|e| format!("Failed to create wallpaper manager: {}", e))?,
            );

            // Initialize database and Steam session
            let (db, steam_session) = tauri::async_runtime::block_on(async {
                let db = LibraryDatabase::new()
                    .await
                    .map_err(|e| format!("Failed to initialize database: {}", e))?;

                // Create and initialize Steam session
                let steam_session = SteamSession::new();
                if let Err(e) = steam_session.initialize().await {
                    log::warn!("Steam session initialization failed: {} - user can authenticate later via Settings", e);
                }

                Ok::<_, String>((db, steam_session))
            })?;

            let state = AppState {
                workshop_client: Arc::new(workshop_client),
                steam_session: Arc::new(steam_session),
                wallpaper_manager,
                db: Arc::new(db),
                download_progress: Arc::new(RwLock::new(HashMap::new())),
            };

            app.manage(state.clone());

            // Start HTTP bridge server in development mode
            #[cfg(all(debug_assertions, feature = "http-bridge"))]
            {
                let bridge_state = Arc::new(state.clone());
                std::thread::spawn(move || {
                    let rt = tokio::runtime::Runtime::new().expect("Failed to create Tokio runtime");
                    rt.block_on(async {
                        if let Err(e) = http_bridge::start_server(bridge_state).await {
                            log::error!("HTTP bridge server failed: {}", e);
                        }
                    });
                });
                log::info!("HTTP bridge server starting on http://127.0.0.1:3030");
            }

            log::info!("Application initialized successfully");

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            // Workshop API
            search_workshop,
            get_workshop_details,
            get_popular_workshop,
            get_recent_workshop,
            unsubscribe_from_workshop,
            download_preview_image,
            // Downloads
            download_wallpaper,
            get_download_progress,
            is_wallpaper_downloaded,
            list_downloaded_wallpapers,
            get_wallpaper_path,
            // Steam Credentials & Auth
            store_steam_credentials,
            has_steam_credentials,
            delete_steam_credentials,
            authenticate_steam,
            get_steam_auth_status,
            retry_steam_auth,
            disconnect_steam,
            // Wallpaper Manager
            start_wallpaper,
            stop_wallpaper,
            pause_wallpaper,
            resume_wallpaper,
            is_wallpaper_running,
            get_current_wallpaper,
            detect_running_wallpaper,
            update_wallpaper_config,
            get_wallpaper_config,
            // Preview
            start_preview,
            stop_preview,
            is_preview_running,
            // Library
            refresh_library_author_names,
            add_to_library,
            get_library_wallpaper,
            list_library,
            toggle_favorite,
            delete_from_library,
            create_collection,
            list_collections,
            delete_collection,
            add_to_collection,
            get_library_stats,
            // System Service
            install_service,
            enable_service,
            disable_service,
            start_service,
            stop_service,
            get_service_status,
            // Steam Auth
            check_steam_installation,
            check_steamcmd_installation,
            // Theme
            get_theme_colors,
            // Dev Logs
            get_logs,
            get_logs_since,
            clear_logs,
            get_log_count,
        ])
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                // Block window close until Steam session is properly closed
                let app_handle = window.app_handle();
                if let Some(state) = app_handle.try_state::<AppState>() {
                    let steam_session = state.steam_session.clone();
                    log::info!("Window closing requested, cleaning up Steam session...");

                    // Block the close request while we cleanup
                    api.prevent_close();

                    // Spawn cleanup task that will exit the app after completion
                    tauri::async_runtime::spawn(async move {
                        steam_session.close().await;
                        log::info!("Steam session closed successfully");

                        // Give SteamCMD extra time to write config files
                        tokio::time::sleep(tokio::time::Duration::from_millis(1500)).await;
                        log::info!("Cleanup complete, exiting application");

                        // Exit the process cleanly
                        std::process::exit(0);
                    });
                }
            }
        })
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
