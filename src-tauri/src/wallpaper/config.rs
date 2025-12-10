use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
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
            fs::create_dir_all(&config_dir)
                .context("Failed to create config directory")?;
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

        let content = fs::read_to_string(&config_path)
            .context("Failed to read config file")?;

        let config: Self = serde_json::from_str(&content)
            .context("Failed to parse config file")?;

        Ok(config)
    }

    /// Save config to disk
    pub fn save(&self) -> Result<()> {
        let config_path = Self::get_config_path()?;

        let content = serde_json::to_string_pretty(self)
            .context("Failed to serialize config")?;

        fs::write(&config_path, content)
            .context("Failed to write config file")?;

        log::info!("Saved wallpaper config to {:?}", config_path);
        Ok(())
    }

    /// Detect the primary monitor using xrandr
    fn get_primary_monitor() -> String {
        // Try to get primary monitor from xrandr
        if let Ok(output) = Command::new("xrandr")
            .arg("--listmonitors")
            .output()
        {
            if let Ok(stdout) = String::from_utf8(output.stdout) {
                // Parse output to find first monitor
                // Format: "Monitors: 2\n 0: +*DP-2 3440/800x1440/335+0+0  DP-2"
                for line in stdout.lines() {
                    if line.contains(":") && line.contains("+") {
                        // Extract monitor name (last token)
                        if let Some(monitor) = line.split_whitespace().last() {
                            log::info!("Detected primary monitor: {}", monitor);
                            return monitor.to_string();
                        }
                    }
                }
            }
        }

        // Fallback to DP-2 if detection fails
        log::warn!("Failed to detect monitor, using fallback: DP-2");
        "DP-2".to_string()
    }

    pub fn to_cli_args(&self, wallpaper_path: &PathBuf) -> Vec<String> {
        let monitor = Self::get_primary_monitor();

        let mut args = vec![
            "--screen-root".to_string(),
            monitor,
            "--bg".to_string(),
            wallpaper_path.to_string_lossy().to_string(),
            "--fps".to_string(),
            self.fps.to_string(),
        ];

        if !self.audio_enabled {
            args.push("--silent".to_string());
        } else {
            args.push("--volume".to_string());
            args.push(self.volume.to_string());
        }

        if !self.mouse_input_enabled {
            args.push("--disable-mouse".to_string());
        }

        args
    }
}
