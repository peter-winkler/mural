use crate::system::host_command;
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
        // The unit is read by the *host's* systemd, so it must live in the
        // host config dir even when we run inside Flatpak.
        let config_dir =
            host_command::host_config_dir().context("Failed to get host config directory")?;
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

    /// Locate the mural-runtime binary for embedding in the service wrapper.
    fn find_mural_runtime() -> Option<PathBuf> {
        crate::wallpaper::native_runtime::find_mural_runtime().ok()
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

        let mural_runtime_path = Self::find_mural_runtime()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| "mural-runtime".to_string()); // fallback: PATH lookup at runtime

        // Create a wrapper script that reads the wallpaper and settings from config
        let wrapper_script_path = config_path.parent().unwrap().join("start-wallpaper.sh");
        let wrapper_content = format!(
            r#"#!/bin/bash
# Mural - Wallpaper Wrapper Script
# This script is managed by the app - do not edit manually

WALLPAPER_CONFIG="{config_file}"
SETTINGS_FILE="{settings_file}"
LWE_PATH="{lwe_path}"
# Command that starts mural-runtime (re-enters the sandbox for Flatpak installs).
MURAL_RUNTIME=({mural_runtime_cmd})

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

# ── Mural native wallpaper (mural-runtime) ────────────────────────────────────
if [ -f "$WALLPAPER/mural.json" ]; then
    if ! command -v "${{MURAL_RUNTIME[0]}}" >/dev/null 2>&1; then
        echo "mural-runtime not found: ${{MURAL_RUNTIME[0]}}" >&2
        exit 1
    fi

    MONITOR_NAME=""
    if command -v jq &>/dev/null && [ -f "$SETTINGS_FILE" ]; then
        MONITOR_NAME=$(jq -r '.monitor // empty' "$SETTINGS_FILE" 2>/dev/null)
    fi

    if [ -n "$MONITOR_NAME" ] && [ "$MONITOR_NAME" != "null" ]; then
        echo "Starting mural-runtime: ${{MURAL_RUNTIME[*]}} $WALLPAPER --output $MONITOR_NAME"
        exec "${{MURAL_RUNTIME[@]}}" "$WALLPAPER" --output "$MONITOR_NAME"
    fi
    echo "Starting mural-runtime: ${{MURAL_RUNTIME[*]}} $WALLPAPER"
    exec "${{MURAL_RUNTIME[@]}}" "$WALLPAPER"
fi

# ── linux-wallpaperengine (lwe) ───────────────────────────────────────────────
# Read settings from JSON (using jq if available, otherwise use defaults)
FPS=30
VOLUME=50
AUDIO_ENABLED=true
MOUSE_ENABLED=true
AUTO_PAUSE_FULLSCREEN=false
MONITOR=""

if command -v jq &>/dev/null && [ -f "$SETTINGS_FILE" ]; then
    FPS=$(jq -r '.fps // 30' "$SETTINGS_FILE" 2>/dev/null || echo 30)
    VOLUME=$(jq -r '.volume // 50' "$SETTINGS_FILE" 2>/dev/null || echo 50)
    AUDIO_ENABLED=$(jq -r '.audio_enabled // true' "$SETTINGS_FILE" 2>/dev/null || echo true)
    MOUSE_ENABLED=$(jq -r '.mouse_input_enabled // true' "$SETTINGS_FILE" 2>/dev/null || echo true)
    AUTO_PAUSE_FULLSCREEN=$(jq -r 'if .no_fullscreen_pause == true then false else (.auto_pause_on_fullscreen // false) end' "$SETTINGS_FILE" 2>/dev/null || echo false)
    MONITOR=$(jq -r '.monitor // empty' "$SETTINGS_FILE" 2>/dev/null)
fi

# If no monitor configured or null, detect primary monitor
if [ -z "$MONITOR" ] || [ "$MONITOR" = "null" ]; then
    MONITOR=$(xrandr --listmonitors 2>/dev/null | grep -E '^\s*[0-9]+:' | head -1 | awk '{{print $NF}}')
fi

# Final fallback
if [ -z "$MONITOR" ]; then
    MONITOR="DP-2"
fi

# Build command arguments as an array so paths with spaces remain one argument.
ARGS=(--screen-root "$MONITOR" --bg "$WALLPAPER" --fps "$FPS")

if [ "$AUDIO_ENABLED" = "true" ]; then
    ARGS+=(--volume "$VOLUME")
else
    ARGS+=(--silent)
fi

if [ "$MOUSE_ENABLED" = "false" ]; then
    ARGS+=(--disable-mouse)
fi

if [ "$AUTO_PAUSE_FULLSCREEN" != "true" ]; then
    ARGS+=(--no-fullscreen-pause)
fi

# Mural's own copy of Wallpaper Engine's assets (Settings > Steam Account);
# without it lwe finds a desktop Steam install itself.
WE_ASSETS={we_assets}
if [ -d "$WE_ASSETS/shaders" ]; then
    ARGS+=(--assets-dir "$WE_ASSETS")
fi

# Wallpaper Engine "web" wallpapers: lwe's bundled CEF aborts at startup with
# "close symbol missing" unless libcef.so is preloaded.
if grep -qiE '"type"[[:space:]]*:[[:space:]]*"web"' "$WALLPAPER/project.json" 2>/dev/null; then
    for CEF in "$(dirname "$(readlink -f "$LWE_PATH")")/libcef.so" {cef_candidates}; do
        if [ -f "$CEF" ]; then export LD_PRELOAD="$CEF"; break; fi
    done
fi

echo "Running with: $LWE_PATH ${{ARGS[*]}}"
exec "$LWE_PATH" "${{ARGS[@]}}"
"#,
            config_file = config_path.display(),
            settings_file = settings_path.display(),
            lwe_path = linux_wallpaperengine_path,
            cef_candidates = crate::wallpaper::manager::LWE_CEF_CANDIDATES.join(" "),
            we_assets = host_command::shell_quote(
                &crate::steam::session::managed_wallpaper_engine_dir()
                    .join("assets")
                    .to_string_lossy()
            ),
            mural_runtime_cmd = host_command::runtime_launch_prefix(&mural_runtime_path)
                .iter()
                .map(|w| host_command::shell_quote(w))
                .collect::<Vec<_>>()
                .join(" "),
        );

        fs::write(&wrapper_script_path, wrapper_content)?;

        // Make wrapper executable
        Command::new("chmod")
            .args(["+x", wrapper_script_path.to_str().unwrap()])
            .output()?;

        // Get XDG_RUNTIME_DIR for the current user (typically /run/user/<uid>)
        let runtime_dir =
            std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| String::from("/run/user/1000"));

        // NOTE: HYPRLAND_INSTANCE_SIGNATURE is intentionally NOT baked in - it's
        // per-session and changes on every login, so a captured value would be
        // stale across reboots. The systemd user environment should already have
        // it (Hyprland's exec-once should call `systemctl --user import-environment`).

        let service_content = format!(
            r#"[Unit]
Description=Linux Wallpaper Engine
After=graphical-session.target

[Service]
Type=simple
ExecStart={wrapper_script}
# Retry until the compositor's Wayland socket is available. The service starts
# at login but Hyprland may not have published WAYLAND_DISPLAY yet, causing GTK
# init to fail on the first attempt(s). Retry every 2s with no rate limit -
# once the compositor is up, the next attempt succeeds.
Restart=on-failure
RestartSec=2
StartLimitIntervalSec=0
# Clean shutdown
ExecStop=-/bin/kill -TERM $MAINPID
TimeoutStopSec=5
Environment=DISPLAY=:0
Environment=XDG_SESSION_TYPE=wayland
Environment=WAYLAND_DISPLAY=wayland-1
Environment=XDG_RUNTIME_DIR={runtime_dir}

[Install]
WantedBy=default.target
"#,
            wrapper_script = wrapper_script_path.display(),
            runtime_dir = runtime_dir,
        );

        fs::write(&service_path, service_content).context("Failed to write service file")?;

        log::info!("Service file created at: {:?}", service_path);

        // Reload systemd daemon
        Self::reload_daemon()?;

        Ok(())
    }

    /// Enable the service (auto-start on login)
    pub fn enable_service() -> Result<()> {
        let output = host_command::command("systemctl")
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
        let output = host_command::command("systemctl")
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
        let output = host_command::command("systemctl")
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
        let output = host_command::command("systemctl")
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
        let output = host_command::command("systemctl")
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
        let output = host_command::command("systemctl")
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
        host_command::command("systemctl")
            .args(&["--user", "is-enabled", &format!("{}.service", SERVICE_NAME)])
            .output()
            .map(|output| output.status.success())
            .unwrap_or(false)
    }

    /// Check if service is running
    pub fn is_service_running() -> bool {
        host_command::command("systemctl")
            .args(&["--user", "is-active", &format!("{}.service", SERVICE_NAME)])
            .output()
            .map(|output| output.status.success())
            .unwrap_or(false)
    }

    /// Get service status
    pub fn get_service_status() -> ServiceStatus {
        ServiceStatus {
            installed: Self::get_service_path()
                .ok()
                .map(|p| p.exists())
                .unwrap_or(false),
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
