use crate::system::host_command;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WallpaperConfig {
    pub fps: u32,
    pub quality: PerformancePreset,
    pub audio_enabled: bool,
    pub volume: u8,
    pub mouse_input_enabled: bool,
    pub auto_pause_on_battery: bool,
    pub auto_pause_on_fullscreen: bool,
    pub battery_threshold: u8,
    #[serde(default)]
    pub monitor: Option<String>,
    // New options from linux-wallpaperengine
    #[serde(default = "default_true")]
    pub parallax_enabled: bool,
    #[serde(default)]
    pub no_automute: bool,
    #[serde(default = "default_true")]
    pub audio_processing_enabled: bool,
    #[serde(default)]
    pub scaling: ScalingMode,
    #[serde(default)]
    pub clamping: ClampingMode,
    // Audio reactivity capture persistence
    #[serde(default)]
    pub capture_audio: bool,
    #[serde(default)]
    pub capture_device: Option<String>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub enum ScalingMode {
    #[default]
    Default,
    Stretch,
    Fit,
    Fill,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub enum ClampingMode {
    #[default]
    Default,
    Clamp,
    Border,
    Repeat,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MonitorInfo {
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub primary: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum PerformancePreset {
    Low,
    Medium,
    High,
}

impl Default for WallpaperConfig {
    fn default() -> Self {
        Self {
            fps: 30,
            quality: PerformancePreset::Medium,
            audio_enabled: true,
            volume: 50,
            mouse_input_enabled: true,
            auto_pause_on_battery: false,
            auto_pause_on_fullscreen: false,
            battery_threshold: 20,
            monitor: None,
            // New options - enabled by default for best experience
            parallax_enabled: true,
            no_automute: false,
            audio_processing_enabled: true,
            scaling: ScalingMode::Default,
            clamping: ClampingMode::Default,
            capture_audio: false,
            capture_device: None,
        }
    }
}

impl WallpaperConfig {
    /// Get the config file path
    fn get_config_path() -> Result<PathBuf> {
        let config_dir = dirs::config_dir()
            .context("Failed to get config directory")?
            .join("mural");

        if !config_dir.exists() {
            fs::create_dir_all(&config_dir).context("Failed to create config directory")?;
        }

        Ok(config_dir.join("settings.json"))
    }

    /// Load config from disk, or return default if not found
    pub fn load() -> Self {
        match Self::try_load() {
            Ok(config) => {
                log::info!("Loaded wallpaper config from disk");
                config
            }
            Err(e) => {
                log::info!("Using default config: {}", e);
                Self::default()
            }
        }
    }

    /// Try to load config from disk
    fn try_load() -> Result<Self> {
        let config_path = Self::get_config_path()?;
        if !config_path.exists() {
            anyhow::bail!("Config file not found");
        }

        let content = fs::read_to_string(&config_path).context("Failed to read config file")?;

        let mut config: Self =
            serde_json::from_str(&content).context("Failed to parse config file")?;
        // Older settings had a separate "Ignore fullscreen detection" switch,
        // the inverse of auto-pause; fold it in.
        if serde_json::from_str::<serde_json::Value>(&content)
            .ok()
            .and_then(|v| v["no_fullscreen_pause"].as_bool())
            == Some(true)
        {
            config.auto_pause_on_fullscreen = false;
        }

        Ok(config)
    }

    /// Save config to disk
    pub fn save(&self) -> Result<()> {
        let config_path = Self::get_config_path()?;

        let content = serde_json::to_string_pretty(self).context("Failed to serialize config")?;

        let temp_path = config_path.with_extension("json.tmp");
        let mut temp =
            fs::File::create(&temp_path).context("Failed to create temporary config file")?;
        temp.write_all(content.as_bytes())
            .context("Failed to write temporary config file")?;
        temp.sync_all()
            .context("Failed to sync temporary config file")?;
        drop(temp);
        fs::rename(&temp_path, &config_path).context("Failed to atomically replace config file")?;
        if let Some(parent) = config_path.parent() {
            fs::File::open(parent)
                .and_then(|dir| dir.sync_all())
                .context("Failed to sync config directory")?;
        }

        log::info!("Saved wallpaper config to {:?}", config_path);
        Ok(())
    }

    /// Get list of available monitors. On Wayland ask mural-runtime directly so
    /// connector names survive compositor monitor-index reordering; xrandr is
    /// retained only for X11 sessions.
    pub fn get_available_monitors() -> Vec<MonitorInfo> {
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            if let Ok(runtime) = super::native_runtime::find_mural_runtime() {
                if let Ok(output) = Command::new(runtime).arg("--list-outputs").output() {
                    #[derive(Deserialize)]
                    struct RuntimeOutput {
                        name: String,
                        width: i32,
                        height: i32,
                    }
                    if output.status.success() {
                        if let Ok(outputs) =
                            serde_json::from_slice::<Vec<RuntimeOutput>>(&output.stdout)
                        {
                            let monitors = outputs
                                .into_iter()
                                .map(|output| MonitorInfo {
                                    name: output.name,
                                    width: output.width.max(0) as u32,
                                    height: output.height.max(0) as u32,
                                    primary: false,
                                })
                                .collect();
                            log::info!("Detected Wayland monitors via mural-runtime");
                            return monitors;
                        }
                    }
                }
            }
            // XWayland may still answer xrandr; better than reporting nothing.
            log::warn!("Wayland output discovery failed; falling back to xrandr");
        }

        let mut monitors = Vec::new();
        if let Ok(output) = host_command::command("xrandr")
            .arg("--listmonitors")
            .output()
        {
            if let Ok(stdout) = String::from_utf8(output.stdout) {
                // Parse output format: " 0: +*DP-2 3440/800x1440/335+0+0  DP-2"
                // The * indicates primary monitor
                for line in stdout.lines() {
                    if line.contains(":") && line.contains("+") {
                        let is_primary = line.contains("*");

                        // Extract monitor name (last token)
                        if let Some(name) = line.split_whitespace().last() {
                            // Parse resolution from the format like "3440/800x1440/335+0+0"
                            let mut width = 0u32;
                            let mut height = 0u32;

                            for part in line.split_whitespace() {
                                if part.contains("x") && part.contains("/") {
                                    // Format: 3440/800x1440/335+0+0
                                    if let Some(res_part) = part.split('/').next() {
                                        if let Ok(w) = res_part.parse::<u32>() {
                                            width = w;
                                        }
                                    }
                                    // Get height from between 'x' and next '/'
                                    if let Some(after_x) = part.split('x').nth(1) {
                                        if let Some(h_str) = after_x.split('/').next() {
                                            if let Ok(h) = h_str.parse::<u32>() {
                                                height = h;
                                            }
                                        }
                                    }
                                    break;
                                }
                            }

                            monitors.push(MonitorInfo {
                                name: name.to_string(),
                                width,
                                height,
                                primary: is_primary,
                            });
                        }
                    }
                }
            }
        }

        // Sort so primary is first
        monitors.sort_by(|a, b| b.primary.cmp(&a.primary));

        log::info!(
            "Detected {} monitors: {:?}",
            monitors.len(),
            monitors.iter().map(|m| &m.name).collect::<Vec<_>>()
        );
        monitors
    }

    /// Get the monitor to use (configured or auto-detected)
    /// Return the monitor index (0-based) for mural-runtime's `--monitor` flag.
    /// Maps the configured monitor name to its position in `get_available_monitors()`.
    pub fn monitor_index(&self) -> u32 {
        if let Some(ref name) = self.monitor {
            let monitors = Self::get_available_monitors();
            if let Some(idx) = monitors.iter().position(|m| &m.name == name) {
                return idx as u32;
            }
        }
        0
    }

    fn get_monitor(&self) -> String {
        // Use configured monitor if set
        if let Some(ref monitor) = self.monitor {
            log::info!("Using configured monitor: {}", monitor);
            return monitor.clone();
        }

        // Auto-detect: use primary monitor or first available
        let monitors = Self::get_available_monitors();
        if let Some(monitor) = monitors.first() {
            log::info!("Auto-detected monitor: {}", monitor.name);
            return monitor.name.clone();
        }

        // Fallback
        log::warn!("Failed to detect monitor, using fallback: DP-2");
        "DP-2".to_string()
    }

    pub fn to_cli_args(&self, wallpaper_path: &PathBuf) -> Vec<String> {
        let monitor = self.get_monitor();

        let mut args = vec![
            "--screen-root".to_string(),
            monitor,
            "--bg".to_string(),
            wallpaper_path.to_string_lossy().to_string(),
            "--fps".to_string(),
            self.fps.to_string(),
        ];

        // Wallpaper Engine's shared assets: Mural's own copy when there is
        // one, else lwe finds a desktop Steam install itself.
        if let Some((assets, "mural")) = crate::steam::wallpaper_engine_assets() {
            args.push("--assets-dir".to_string());
            args.push(assets.to_string_lossy().to_string());
        }

        // Audio settings
        if !self.audio_enabled {
            args.push("--silent".to_string());
        } else {
            args.push("--volume".to_string());
            args.push(self.volume.to_string());
        }

        if self.no_automute {
            args.push("--noautomute".to_string());
        }

        if !self.audio_processing_enabled {
            args.push("--no-audio-processing".to_string());
        }

        // Input settings
        if !self.mouse_input_enabled {
            args.push("--disable-mouse".to_string());
        }

        // Visual settings
        if !self.parallax_enabled {
            args.push("--disable-parallax".to_string());
        }

        // Scaling mode
        match self.scaling {
            ScalingMode::Default => {}
            ScalingMode::Stretch => {
                args.push("--scaling".to_string());
                args.push("stretch".to_string());
            }
            ScalingMode::Fit => {
                args.push("--scaling".to_string());
                args.push("fit".to_string());
            }
            ScalingMode::Fill => {
                args.push("--scaling".to_string());
                args.push("fill".to_string());
            }
        }

        // Clamping mode
        match self.clamping {
            ClampingMode::Default => {}
            ClampingMode::Clamp => {
                args.push("--clamping".to_string());
                args.push("clamp".to_string());
            }
            ClampingMode::Border => {
                args.push("--clamping".to_string());
                args.push("border".to_string());
            }
            ClampingMode::Repeat => {
                args.push("--clamping".to_string());
                args.push("repeat".to_string());
            }
        }

        // Fullscreen pause
        if !self.auto_pause_on_fullscreen {
            args.push("--no-fullscreen-pause".to_string());
        }

        args
    }
}
