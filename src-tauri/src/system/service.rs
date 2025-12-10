use anyhow::{Context, Result};
use directories::BaseDirs;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

const SERVICE_NAME: &str = "linux-wallpaperengine";

pub struct SystemService;

impl SystemService {
    /// Get the systemd user service file path
    fn get_service_path() -> Result<PathBuf> {
        let base_dirs = BaseDirs::new().context("Failed to get base directories")?;
        let config_dir = base_dirs.config_dir();
        let systemd_dir = config_dir.join("systemd/user");

        Ok(systemd_dir.join(format!("{}.service", SERVICE_NAME)))
    }

    /// Get the config file path for storing the current wallpaper
    fn get_wallpaper_config_path() -> Result<PathBuf> {
        let base_dirs = BaseDirs::new().context("Failed to get base directories")?;
        let config_dir = base_dirs.config_dir();
        let app_config_dir = config_dir.join("mural");

        fs::create_dir_all(&app_config_dir)?;
        Ok(app_config_dir.join("current-wallpaper"))
    }

    /// Save the current wallpaper path to config
    pub fn save_current_wallpaper(wallpaper_path: &str) -> Result<()> {
        let config_path = Self::get_wallpaper_config_path()?;
        fs::write(&config_path, wallpaper_path)?;
        log::info!("Saved current wallpaper to: {:?}", config_path);
        Ok(())
    }

    /// Get the saved wallpaper path
    #[allow(dead_code)]
    pub fn get_saved_wallpaper() -> Result<Option<String>> {
        let config_path = Self::get_wallpaper_config_path()?;
        if config_path.exists() {
            let content = fs::read_to_string(&config_path)?;
            let trimmed = content.trim();
            if !trimmed.is_empty() {
                return Ok(Some(trimmed.to_string()));
            }
        }
        Ok(None)
    }

    /// Get the settings.json path
    fn get_settings_path() -> Result<PathBuf> {
        let base_dirs = BaseDirs::new().context("Failed to get base directories")?;
        let config_dir = base_dirs.config_dir();
        let app_config_dir = config_dir.join("mural");

        Ok(app_config_dir.join("settings.json"))
    }

    /// Create the systemd service file for linux-wallpaperengine
    pub fn install_service(linux_wallpaperengine_path: &str) -> Result<()> {
        let service_path = Self::get_service_path()?;
        let config_path = Self::get_wallpaper_config_path()?;
        let settings_path = Self::get_settings_path()?;

        // Create parent directory if it doesn't exist
        if let Some(parent) = service_path.parent() {
            fs::create_dir_all(parent)?;
        }

        // Create a wrapper script that reads the wallpaper and settings from config
        let wrapper_script_path = config_path.parent().unwrap().join("start-wallpaper.sh");
        let wrapper_content = format!(
            r#"#!/bin/bash
# Wallpaper Engine Browser - Wrapper Script
# This script is managed by the app - do not edit manually

WALLPAPER_CONFIG="{config_file}"
SETTINGS_FILE="{settings_file}"
LWE_PATH="{lwe_path}"

# Read wallpaper path
if [ ! -f "$WALLPAPER_CONFIG" ]; then
    echo "No wallpaper configured" >&2
    exit 1
fi

WALLPAPER=$(cat "$WALLPAPER_CONFIG" 2>/dev/null)
if [ -z "$WALLPAPER" ]; then
    echo "Empty wallpaper path" >&2
    exit 1
fi

# Read settings from JSON (using jq if available, otherwise use defaults)
FPS=30
VOLUME=50
AUDIO_ENABLED=true
MOUSE_ENABLED=true

if command -v jq &>/dev/null && [ -f "$SETTINGS_FILE" ]; then
    FPS=$(jq -r '.fps // 30' "$SETTINGS_FILE" 2>/dev/null || echo 30)
    VOLUME=$(jq -r '.volume // 50' "$SETTINGS_FILE" 2>/dev/null || echo 50)
    AUDIO_ENABLED=$(jq -r '.audio_enabled // true' "$SETTINGS_FILE" 2>/dev/null || echo true)
    MOUSE_ENABLED=$(jq -r '.mouse_input_enabled // true' "$SETTINGS_FILE" 2>/dev/null || echo true)
fi

# Detect primary monitor
MONITOR=$(xrandr --listmonitors 2>/dev/null | grep -E '^\s*[0-9]+:' | head -1 | awk '{{print $NF}}')
if [ -z "$MONITOR" ]; then
    MONITOR="DP-2"  # Fallback
fi

# Build command arguments
ARGS="--screen-root $MONITOR --bg $WALLPAPER --fps $FPS"

if [ "$AUDIO_ENABLED" = "true" ]; then
    ARGS="$ARGS --volume $VOLUME"
else
    ARGS="$ARGS --silent"
fi

if [ "$MOUSE_ENABLED" = "false" ]; then
    ARGS="$ARGS --disable-mouse"
fi

echo "Running with: $LWE_PATH $ARGS"
exec $LWE_PATH $ARGS
"#,
            config_file = config_path.display(),
            settings_file = settings_path.display(),
            lwe_path = linux_wallpaperengine_path
        );

        fs::write(&wrapper_script_path, wrapper_content)?;

        // Make wrapper executable
        Command::new("chmod")
            .args(["+x", wrapper_script_path.to_str().unwrap()])
            .output()?;

        // Get XDG_RUNTIME_DIR for the current user (typically /run/user/<uid>)
        let runtime_dir = std::env::var("XDG_RUNTIME_DIR")
            .unwrap_or_else(|_| String::from("/run/user/1000"));

        // Get Hyprland signature if available
        let hyprland_sig = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").unwrap_or_default();

        let service_content = format!(
            r#"[Unit]
Description=Linux Wallpaper Engine
After=graphical-session.target

[Service]
Type=simple
ExecStart={wrapper_script}
# Don't auto-restart - app controls lifecycle to avoid race conditions
Restart=no
# Clean shutdown
ExecStop=/bin/kill -TERM $MAINPID
TimeoutStopSec=5
Environment=DISPLAY=:0
Environment=XDG_SESSION_TYPE=wayland
Environment=WAYLAND_DISPLAY=wayland-1
Environment=XDG_RUNTIME_DIR={runtime_dir}
Environment=HYPRLAND_INSTANCE_SIGNATURE={hyprland_sig}

[Install]
WantedBy=default.target
"#,
            wrapper_script = wrapper_script_path.display(),
            runtime_dir = runtime_dir,
            hyprland_sig = hyprland_sig
        );

        fs::write(&service_path, service_content)
            .context("Failed to write service file")?;

        log::info!("Service file created at: {:?}", service_path);

        // Reload systemd daemon
        Self::reload_daemon()?;

        Ok(())
    }

    /// Enable the service (auto-start on login)
    pub fn enable_service() -> Result<()> {
        let output = Command::new("systemctl")
            .args(&["--user", "enable", &format!("{}.service", SERVICE_NAME)])
            .output()
            .context("Failed to enable service")?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            anyhow::bail!("Failed to enable service: {}", stderr);
        }

        log::info!("Service enabled");
        Ok(())
    }

    /// Disable the service
    pub fn disable_service() -> Result<()> {
        let output = Command::new("systemctl")
            .args(&["--user", "disable", &format!("{}.service", SERVICE_NAME)])
            .output()
            .context("Failed to disable service")?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            log::warn!("Failed to disable service: {}", stderr);
        }

        log::info!("Service disabled");
        Ok(())
    }

    /// Start the service
    pub fn start_service() -> Result<()> {
        let output = Command::new("systemctl")
            .args(&["--user", "start", &format!("{}.service", SERVICE_NAME)])
            .output()
            .context("Failed to start service")?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            anyhow::bail!("Failed to start service: {}", stderr);
        }

        log::info!("Service started");
        Ok(())
    }

    /// Stop the service
    pub fn stop_service() -> Result<()> {
        let output = Command::new("systemctl")
            .args(&["--user", "stop", &format!("{}.service", SERVICE_NAME)])
            .output()
            .context("Failed to stop service")?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            log::warn!("Failed to stop service: {}", stderr);
        }

        log::info!("Service stopped");
        Ok(())
    }

    /// Restart the service (used when wallpaper changes)
    #[allow(dead_code)]
    pub fn restart_service() -> Result<()> {
        let output = Command::new("systemctl")
            .args(&["--user", "restart", &format!("{}.service", SERVICE_NAME)])
            .output()
            .context("Failed to restart service")?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            anyhow::bail!("Failed to restart service: {}", stderr);
        }

        log::info!("Service restarted");
        Ok(())
    }

    /// Reload systemd daemon
    fn reload_daemon() -> Result<()> {
        let output = Command::new("systemctl")
            .args(&["--user", "daemon-reload"])
            .output()
            .context("Failed to reload systemd daemon")?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            log::warn!("Failed to reload daemon: {}", stderr);
        }

        Ok(())
    }

    /// Check if service is enabled
    pub fn is_service_enabled() -> bool {
        Command::new("systemctl")
            .args(&["--user", "is-enabled", &format!("{}.service", SERVICE_NAME)])
            .output()
            .map(|output| output.status.success())
            .unwrap_or(false)
    }

    /// Check if service is running
    pub fn is_service_running() -> bool {
        Command::new("systemctl")
            .args(&["--user", "is-active", &format!("{}.service", SERVICE_NAME)])
            .output()
            .map(|output| output.status.success())
            .unwrap_or(false)
    }

    /// Get service status
    pub fn get_service_status() -> ServiceStatus {
        ServiceStatus {
            installed: Self::get_service_path().ok().map(|p| p.exists()).unwrap_or(false),
            enabled: Self::is_service_enabled(),
            running: Self::is_service_running(),
        }
    }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct ServiceStatus {
    pub installed: bool,
    pub enabled: bool,
    pub running: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_service_status() {
        let status = SystemService::get_service_status();
        println!("Service status: {:?}", status);
    }
}
