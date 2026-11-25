mod audio;
mod commands;
mod library;
mod logging;
mod preview_server;
mod steam;
mod system;
pub mod wallpaper;

#[cfg(feature = "http-bridge")]
mod http_bridge;

use audio::AudioManager;
use library::LibraryDatabase;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;

/// Port of the in-process video preview HTTP server. Set once at startup.
pub static PREVIEW_SERVER_PORT: once_cell::sync::OnceCell<u16> = once_cell::sync::OnceCell::new();

/// Return the port the preview file server is listening on.
#[tauri::command]
fn get_preview_server_port() -> u16 {
    PREVIEW_SERVER_PORT.get().copied().unwrap_or(0)
}
use steam::api::get_api_key_from_keyring;
use steam::{SteamSession, WorkshopClient};
use system::TrayManager;
use tauri::Manager;
use tokio::sync::RwLock;
use wallpaper::WallpaperManager;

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

/// Application state shared across all command handlers.
#[derive(Clone)]
pub struct AppState {
    pub workshop_client: Arc<WorkshopClient>,
    pub steam_session: Arc<SteamSession>,
    pub wallpaper_manager: Arc<WallpaperManager>,
    pub db: Arc<LibraryDatabase>,
    pub download_progress: Arc<RwLock<HashMap<String, DownloadProgress>>>,
    pub audio_manager: Arc<AudioManager>,
}

impl AppState {
    /// Update download progress for a workshop item.
    pub async fn set_download_progress(
        &self,
        workshop_id: &str,
        status: DownloadStatus,
        message: Option<String>,
    ) {
        let mut progress = self.download_progress.write().await;
        progress.insert(
            workshop_id.to_string(),
            DownloadProgress {
                workshop_id: workshop_id.to_string(),
                status,
                message,
                bytes_downloaded: None,
            },
        );
    }
}

/// Initialize logging with our buffered logger.
fn init_logging() {
    logging::BufferedLogger::init();
}

// Run HTTP bridge server without Tauri window (for browser debugging)
#[cfg(all(debug_assertions, feature = "http-bridge"))]
fn run_http_bridge_only() {
    log::info!("Starting HTTP Bridge server (no Tauri window)");

    let api_key = get_api_key_from_keyring().or_else(|| std::env::var("STEAM_API_KEY").ok());
    if api_key.is_none() {
        log::warn!("Steam API key not set. Search functionality will be limited.");
    }
    let workshop_client = WorkshopClient::new(api_key);

    let wallpaper_manager =
        Arc::new(WallpaperManager::new().expect("Failed to create wallpaper manager"));

    let rt = tokio::runtime::Runtime::new().expect("Failed to create Tokio runtime");
    let (db, steam_session) = rt.block_on(async {
        let db = LibraryDatabase::new()
            .await
            .expect("Failed to initialize database");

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
        audio_manager: Arc::new(AudioManager::new()),
    });

    rt.block_on(async {
        if let Err(e) = http_bridge::start_server(state).await {
            log::error!("HTTP bridge server failed: {}", e);
        }
    });
}

/// Whether the system tray was created (see `setup`).
static TRAY_AVAILABLE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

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
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.show();
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            // Setup system tray. libappindicator-sys panics (rather than
            // erroring) when no appindicator library is installed; a missing
            // tray must not take the whole app down.
            let handle = app.handle().clone();
            match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                TrayManager::setup_tray(&handle)
            })) {
                Ok(Ok(())) => TRAY_AVAILABLE.store(true, std::sync::atomic::Ordering::Relaxed),
                Ok(Err(e)) => log::warn!("System tray unavailable: {e}"),
                Err(_) => log::warn!(
                    "System tray unavailable: no (ayatana-)appindicator3 library; closing the window will quit"
                ),
            }

            // Read Steam API key from keyring first, then fall back to environment variable
            let api_key = get_api_key_from_keyring()
                .or_else(|| std::env::var("STEAM_API_KEY").ok());
            if api_key.is_some() {
                log::info!("Steam API key loaded from keyring or environment");
            } else {
                log::warn!(
                    "Steam API key not configured. Search functionality will be limited to popular wallpapers. \
                     Configure via Settings > Steam API Key."
                );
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

                let steam_session = SteamSession::new();
                if let Err(e) = steam_session.initialize().await {
                    log::warn!(
                        "Steam session initialization failed: {} - user can authenticate later via Settings",
                        e
                    );
                }

                Ok::<_, String>((db, steam_session))
            })?;

            let state = AppState {
                workshop_client: Arc::new(workshop_client),
                steam_session: Arc::new(steam_session),
                wallpaper_manager,
                db: Arc::new(db),
                download_progress: Arc::new(RwLock::new(HashMap::new())),
                audio_manager: Arc::new(AudioManager::new()),
            };

            app.manage(state.clone());

            // Auto-resume audio capture if it was running when the app last closed.
            {
                let cfg = state.wallpaper_manager.get_config();
                if cfg.capture_audio {
                    if let Err(e) = state.audio_manager.start(cfg.capture_device) {
                        log::warn!("Failed to auto-start audio capture: {}", e);
                    }
                }
            }

            // Start in-process video preview HTTP server (used by creator preview panel).
            // Also serves the embedded frontend at / — this sidesteps webkit2gtk's
            // broken tauri:// custom URI scheme handler under some desktop launchers.
            let port = tauri::async_runtime::block_on(preview_server::start());
            let _ = PREVIEW_SERVER_PORT.set(port);

            // Navigate the main window to the HTTP frontend instead of tauri://localhost.
            if let Some(window) = app.get_webview_window("main") {
                let url = format!("http://127.0.0.1:{port}/");
                if let Ok(parsed) = url.parse::<tauri::Url>() {
                    let _ = window.navigate(parsed);
                }
            }

            // Spawn background task: keep the detected mural-runtime socket up to date
            // for property updates and reload commands. Runs at 2-second intervals.
            {
                let wm = Arc::clone(&state.wallpaper_manager);
                tauri::async_runtime::spawn(async move {
                    let interval = tokio::time::Duration::from_secs(2);
                    loop {
                        tokio::time::sleep(interval).await;
                        // Only re-detect when we don't already own a runtime.
                        if !wm.is_using_native_runtime() {
                            let manager = Arc::clone(&wm);
                            let _ = tauri::async_runtime::spawn_blocking(move || manager.detect_running_wallpaper()).await;
                        }
                    }
                });
            }

            // Start HTTP bridge server in development mode
            #[cfg(all(debug_assertions, feature = "http-bridge"))]
            {
                let bridge_state = Arc::new(state.clone());
                std::thread::spawn(move || {
                    let rt =
                        tokio::runtime::Runtime::new().expect("Failed to create Tokio runtime");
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
            commands::search_workshop,
            commands::get_workshop_details,
            commands::get_popular_workshop,
            commands::get_recent_workshop,
            commands::unsubscribe_from_workshop,
            commands::download_preview_image,
            // Downloads
            commands::download_wallpaper,
            commands::get_download_progress,
            commands::is_wallpaper_downloaded,
            commands::list_downloaded_wallpapers,
            commands::get_wallpaper_path,
            // Steam Credentials & Auth
            commands::store_steam_credentials,
            commands::has_steam_credentials,
            commands::delete_steam_credentials,
            commands::authenticate_steam,
            commands::get_steam_auth_status,
            commands::retry_steam_auth,
            commands::disconnect_steam,
            // Wallpaper Manager
            commands::start_wallpaper,
            commands::stop_wallpaper,
            commands::pause_wallpaper,
            commands::resume_wallpaper,
            commands::is_wallpaper_running,
            commands::get_current_wallpaper,
            commands::detect_running_wallpaper,
            commands::update_wallpaper_config,
            commands::get_wallpaper_config,
            commands::get_available_monitors,
            // wallpiper renderer diagnostics
            commands::get_wallpiper_status,
            // Preview
            commands::start_preview,
            commands::stop_preview,
            commands::is_preview_running,
            // Warnings
            commands::get_wallpaper_warnings,
            commands::clear_wallpaper_warnings,
            // Service mode check
            commands::is_using_service,
            // Native Mural wallpapers
            commands::get_wallpaper_kind,
            commands::get_native_wallpaper_manifest,
            commands::get_native_wallpaper_properties,
            commands::set_wallpaper_property,
            commands::reload_wallpaper,
            commands::is_using_native_runtime,
            // Library
            commands::refresh_library_author_names,
            commands::refresh_library_previews,
            commands::add_to_library,
            commands::get_library_wallpaper,
            commands::get_library_wallpaper_by_workshop_id,
            commands::list_library,
            commands::toggle_favorite,
            commands::delete_from_library,
            commands::create_collection,
            commands::list_collections,
            commands::delete_collection,
            commands::add_to_collection,
            commands::get_library_stats,
            // System Service
            commands::install_service,
            commands::enable_service,
            commands::disable_service,
            commands::start_service,
            commands::stop_service,
            commands::get_service_status,
            // Steam Auth
            commands::check_steam_installation,
            commands::check_steamcmd_installation,
            // Theme & Desktop
            commands::get_theme_colors,
            commands::is_tiling_wm,
            // Steam API Key Management
            commands::has_steam_api_key,
            commands::get_steam_api_key_masked,
            commands::set_steam_api_key,
            commands::clear_steam_api_key,
            // Dev Logs
            commands::get_logs,
            commands::get_logs_since,
            commands::clear_logs,
            commands::get_log_count,
            // Audio Reactivity
            commands::start_audio_capture,
            commands::stop_audio_capture,
            commands::is_audio_capturing,
            commands::get_audio_state,
            commands::list_audio_devices,
            // Creator
            commands::create_wallpaper,
            commands::list_creator_wallpapers,
            commands::get_creator_wallpaper,
            commands::read_creator_file,
            commands::write_creator_file,
            commands::save_creator_manifest,
            commands::delete_creator_wallpaper,
            commands::get_creator_wallpaper_kind,
            commands::add_scene_layer,
            commands::remove_scene_layer,
            commands::reorder_scene_layers,
            commands::import_creator_file,
            commands::generate_preview_html,
            commands::convert_workshop_wallpaper,
            get_preview_server_port,
            // Community Store
            commands::list_store_wallpapers,
            commands::get_store_wallpaper,
            commands::install_store_wallpaper,
            commands::is_store_wallpaper_installed,
            commands::publish_to_store,
        ])
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                // Without a tray there is no way back to a hidden window: quit.
                if !TRAY_AVAILABLE.load(std::sync::atomic::Ordering::Relaxed) {
                    return;
                }
                // Hide to tray instead of exiting — keeps audio capture, the audio push
                // loop, and any running wallpaper alive while the UI is not visible.
                // The user can quit via the tray "Quit" item when they actually want to exit.
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
