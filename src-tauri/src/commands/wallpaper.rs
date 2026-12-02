//! Wallpaper playback control commands.

use std::path::Path;

use crate::wallpaper::wallpiper::{self, WallpiperStatus};

use crate::system::SystemService;
use crate::wallpaper::{
    detect_wallpaper_kind, is_mural_wallpaper, MonitorInfo, MuralManifest, WallpaperConfig,
    WallpaperKind, WallpaperWarning,
};
use crate::AppState;
use tauri::State;

use super::CommandResultExt;

#[tauri::command]
pub async fn start_wallpaper(
    wallpaper_path: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    log::info!("start_wallpaper called with path: '{}'", wallpaper_path);

    if wallpaper_path.is_empty() {
        log::error!("start_wallpaper called with empty path!");
        return Err("Wallpaper path cannot be empty".to_string());
    }

    let manager = state.wallpaper_manager.clone();
    tauri::async_runtime::spawn_blocking(move || {
        // Save the wallpaper path so the service can use it on restart.
        SystemService::save_current_wallpaper(&wallpaper_path)
            .map_cmd_err("Failed to save wallpaper config")?;
        manager
            .start_wallpaper(&wallpaper_path)
            .map_cmd_err("Failed to start wallpaper")
    })
    .await
    .map_err(|e| format!("Wallpaper start task failed: {e}"))?
}

#[tauri::command]
pub async fn stop_wallpaper(state: State<'_, AppState>) -> Result<(), String> {
    log::info!("stop_wallpaper called");
    let manager = state.wallpaper_manager.clone();
    tauri::async_runtime::spawn_blocking(move || {
        manager
            .stop_wallpaper()
            .map_cmd_err("Failed to stop wallpaper")
    })
    .await
    .map_err(|e| format!("Wallpaper stop task failed: {e}"))?
}

#[tauri::command]
pub async fn pause_wallpaper(state: State<'_, AppState>) -> Result<(), String> {
    log::info!("pause_wallpaper called");
    state
        .wallpaper_manager
        .pause_wallpaper()
        .map_cmd_err("Failed to pause wallpaper")
}

#[tauri::command]
pub async fn resume_wallpaper(state: State<'_, AppState>) -> Result<(), String> {
    log::info!("resume_wallpaper called");
    state
        .wallpaper_manager
        .resume_wallpaper()
        .map_cmd_err("Failed to resume wallpaper")
}

#[tauri::command]
pub async fn is_wallpaper_running(state: State<'_, AppState>) -> Result<bool, String> {
    Ok(state.wallpaper_manager.is_running())
}

#[tauri::command]
pub async fn get_current_wallpaper(state: State<'_, AppState>) -> Result<Option<String>, String> {
    Ok(state.wallpaper_manager.get_current_wallpaper())
}

/// How a wallpaper directory plays, for the now-playing bar.
#[derive(Debug, serde::Serialize, PartialEq)]
pub struct WallpaperDescription {
    /// "native" (a Mural wallpaper: mural-runtime or mpv) or
    /// "wallpaper_engine" (a Workshop original: linux-wallpaperengine).
    pub engine: &'static str,
    /// The Mural manifest's title, when it has one.
    pub title: Option<String>,
    /// The Workshop item a converted wallpaper came from, or the item itself.
    pub workshop_id: Option<String>,
}

pub fn describe_dir(path: &Path) -> WallpaperDescription {
    match crate::wallpaper::manifest::MuralManifest::load(path) {
        Ok(manifest) => WallpaperDescription {
            engine: "native",
            title: Some(manifest.title).filter(|t| !t.trim().is_empty()),
            workshop_id: manifest.source.and_then(|s| s.workshop_id),
        },
        Err(_) => WallpaperDescription {
            engine: "wallpaper_engine",
            title: None,
            workshop_id: crate::wallpaper::we::workshop_id_of(path),
        },
    }
}

#[tauri::command]
pub async fn describe_wallpaper(path: String) -> Result<WallpaperDescription, String> {
    Ok(describe_dir(Path::new(&path)))
}

#[tauri::command]
pub async fn detect_running_wallpaper(
    state: State<'_, AppState>,
) -> Result<Option<String>, String> {
    let manager = state.wallpaper_manager.clone();
    tauri::async_runtime::spawn_blocking(move || {
        manager
            .detect_running_wallpaper()
            .map_cmd_err("Failed to detect running wallpaper")
    })
    .await
    .map_err(|e| format!("Wallpaper detection task failed: {e}"))?
}

#[tauri::command]
pub async fn update_wallpaper_config(
    config: WallpaperConfig,
    state: State<'_, AppState>,
) -> Result<bool, String> {
    log::info!("update_wallpaper_config called: {:?}", config);

    let manager = state.wallpaper_manager.clone();
    tauri::async_runtime::spawn_blocking(move || {
        if let Err(e) = config.save() {
            log::error!("Failed to save config to disk: {}", e);
        }
        manager.update_config(config).map_err(|e| {
            log::error!("Failed to restart wallpaper: {}", e);
            format!("Failed to apply settings: {}", e)
        })
    })
    .await
    .map_err(|e| format!("Wallpaper configuration task failed: {e}"))?
}

#[tauri::command]
pub async fn get_wallpaper_config(state: State<'_, AppState>) -> Result<WallpaperConfig, String> {
    Ok(state.wallpaper_manager.get_config())
}

#[tauri::command]
pub async fn get_available_monitors() -> Result<Vec<MonitorInfo>, String> {
    Ok(WallpaperConfig::get_available_monitors())
}

// Preview commands

#[tauri::command]
pub async fn start_preview(
    wallpaper_path: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    log::info!("start_preview called with path: '{}'", wallpaper_path);
    let manager = state.wallpaper_manager.clone();
    tauri::async_runtime::spawn_blocking(move || {
        manager
            .start_preview(&wallpaper_path)
            .map_cmd_err("Failed to start preview")
    })
    .await
    .map_err(|e| format!("Preview start task failed: {e}"))?
}

#[tauri::command]
pub async fn stop_preview(state: State<'_, AppState>) -> Result<(), String> {
    log::info!("stop_preview called");
    let manager = state.wallpaper_manager.clone();
    tauri::async_runtime::spawn_blocking(move || {
        manager.stop_preview().map_cmd_err("Failed to stop preview")
    })
    .await
    .map_err(|e| format!("Preview stop task failed: {e}"))?
}

#[tauri::command]
pub async fn is_preview_running(state: State<'_, AppState>) -> Result<bool, String> {
    Ok(state.wallpaper_manager.is_preview_running())
}

// Warnings commands

#[tauri::command]
pub async fn get_wallpaper_warnings(
    state: State<'_, AppState>,
) -> Result<Vec<WallpaperWarning>, String> {
    Ok(state.wallpaper_manager.get_warnings())
}

#[tauri::command]
pub async fn clear_wallpaper_warnings(state: State<'_, AppState>) -> Result<(), String> {
    state.wallpaper_manager.clear_warnings();
    Ok(())
}

#[tauri::command]
pub async fn is_using_service(state: State<'_, AppState>) -> Result<bool, String> {
    Ok(state.wallpaper_manager.is_using_service())
}

// Native Mural wallpaper commands

/// Parse and return the mural.json manifest from a wallpaper directory.
/// Returns an error if the directory does not contain a mural.json.
#[tauri::command]
pub async fn get_native_wallpaper_manifest(
    wallpaper_path: String,
) -> Result<MuralManifest, String> {
    let path = Path::new(&wallpaper_path);
    if !is_mural_wallpaper(path) {
        return Err(format!("No mural.json found in '{}'", wallpaper_path));
    }
    MuralManifest::load(path).map_err(|e| e.to_string())
}

/// Return the wallpaper kind string for a given path.
/// Values: "steam_workshop", "mural_web", "mural_shader", "mural_video"
#[tauri::command]
pub async fn get_wallpaper_kind(wallpaper_path: String) -> Result<String, String> {
    let kind = detect_wallpaper_kind(std::path::Path::new(&wallpaper_path));
    let kind_str = match kind {
        WallpaperKind::SteamWorkshop => "steam_workshop",
        WallpaperKind::MuralWeb => "mural_web",
        WallpaperKind::MuralShader => "mural_shader",
        WallpaperKind::MuralVideo => "mural_video",
        WallpaperKind::MuralScene => "mural_scene",
    };
    Ok(kind_str.to_string())
}

/// Return the resolved default property values for a native Mural wallpaper.
/// Useful for initialising the Properties panel before the user has changed anything.
#[tauri::command]
pub async fn get_native_wallpaper_properties(
    wallpaper_path: String,
) -> Result<std::collections::HashMap<String, serde_json::Value>, String> {
    let path = Path::new(&wallpaper_path);
    let manifest = MuralManifest::load(path).map_err(|e| e.to_string())?;
    Ok(manifest.default_property_values())
}

/// Push a property value to the running mural-runtime wallpaper.
/// No-op when a Steam Workshop / lwe wallpaper is active.
#[tauri::command]
pub async fn set_wallpaper_property(
    state: State<'_, AppState>,
    name: String,
    value: serde_json::Value,
) -> Result<(), String> {
    state
        .wallpaper_manager
        .set_wallpaper_property(&name, &value)
        .await
        .map_err(|e| e.to_string())
}

/// Reload the WebView in the running mural-runtime wallpaper.
/// No-op when a Steam Workshop / lwe wallpaper is active.
#[tauri::command]
pub async fn reload_wallpaper(state: State<'_, AppState>) -> Result<(), String> {
    state
        .wallpaper_manager
        .reload_wallpaper()
        .await
        .map_err(|e| e.to_string())
}

/// Return whether the current wallpaper is running via mural-runtime (Phase 2).
#[tauri::command]
pub async fn is_using_native_runtime(state: State<'_, AppState>) -> Result<bool, String> {
    Ok(state.wallpaper_manager.is_using_native_runtime())
}

/// Read-only prerequisite report for the optional wallpiper renderer.
#[tauri::command]
pub async fn get_wallpiper_status() -> Result<WallpiperStatus, String> {
    tauri::async_runtime::spawn_blocking(wallpiper::check_prerequisites)
        .await
        .map_err(|e| format!("wallpiper check task failed: {e}"))
}

#[cfg(test)]
mod describe_tests {
    use super::*;

    #[test]
    fn native_and_workshop_wallpapers_are_told_apart() {
        let base = std::env::temp_dir().join(format!("mural-describe-{}", std::process::id()));
        let conv = base.join("cybering");
        let steam = base.join("2326102392");
        std::fs::create_dir_all(&conv).unwrap();
        std::fs::create_dir_all(&steam).unwrap();
        std::fs::write(
            conv.join("mural.json"),
            r#"{"version":"1","type":"web","title":"Cybering","entry":"index.html",
               "source":{"kind":"steam_workshop","workshop_id":"2326102392",
               "original_path":"/w","converted_at":"t","converter":"0"}}"#,
        )
        .unwrap();
        assert_eq!(
            describe_dir(&conv),
            WallpaperDescription {
                engine: "native",
                title: Some("Cybering".into()),
                workshop_id: Some("2326102392".into())
            }
        );
        assert_eq!(
            describe_dir(&steam),
            WallpaperDescription { engine: "wallpaper_engine", title: None, workshop_id: Some("2326102392".into()) }
        );
        let _ = std::fs::remove_dir_all(&base);
    }
}
