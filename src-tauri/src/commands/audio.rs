//! Tauri commands for the audio reactivity system.

use crate::audio::AudioState;
use crate::AppState;
use tauri::State;

/// Start audio capture. No-op if already running.
///
/// `device_name`: optional substring to match against available input device names.
/// If omitted, a monitor/loopback source is preferred, with fallback to default input.
#[tauri::command]
pub async fn start_audio_capture(
    device_name: Option<String>,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state
        .audio_manager
        .start(device_name.clone())
        .map_err(|e| e.to_string())?;
    state
        .wallpaper_manager
        .set_capture_audio(true, device_name);
    Ok(())
}

/// Stop audio capture and zero all audio state.
#[tauri::command]
pub async fn stop_audio_capture(state: State<'_, AppState>) -> Result<(), String> {
    state.audio_manager.stop();
    state.wallpaper_manager.set_capture_audio(false, None);
    Ok(())
}

/// Returns true if audio capture is currently running.
#[tauri::command]
pub async fn is_audio_capturing(state: State<'_, AppState>) -> Result<bool, String> {
    Ok(state.audio_manager.is_running())
}

/// Returns the current audio analysis snapshot.
///
/// Intended to be polled by the frontend (e.g. every animation frame) to drive
/// `window.MuralAudio` in wallpapers rendered by mural-runtime.
#[tauri::command]
pub async fn get_audio_state(state: State<'_, AppState>) -> Result<AudioState, String> {
    Ok(state.audio_manager.get_state())
}

/// Returns the names of all available audio input devices.
///
/// Device names containing "monitor" are loopback sources suitable for
/// capturing system audio output.
#[tauri::command]
pub async fn list_audio_devices(_state: State<'_, AppState>) -> Result<Vec<String>, String> {
    Ok(crate::audio::AudioManager::list_devices())
}
