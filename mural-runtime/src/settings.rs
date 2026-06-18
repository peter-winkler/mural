//! Mural runtime settings, read from `~/.config/mural/settings.json`.
//!
//! The native backend previously ignored this file entirely — `fps`,
//! `auto_pause_on_fullscreen` and `auto_pause_on_battery` were honoured only by
//! the linux-wallpaperengine fallback. This module loads the subset the runtime
//! acts on, with defaults that preserve the old always-on behaviour when the
//! file is missing or a field is absent.

use std::path::PathBuf;

/// Runtime-relevant slice of the Mural settings file.
#[derive(Debug, Clone)]
pub struct Settings {
    /// Target render frame rate. The render loop is throttled to this; 0 or a
    /// value at/above the display refresh means "uncapped".
    pub fps: u32,
    /// Pause rendering while a fullscreen window occludes the wallpaper output.
    pub auto_pause_on_fullscreen: bool,
    /// Pause rendering while running on battery below `battery_threshold`.
    pub auto_pause_on_battery: bool,
    /// Battery percentage at/below which `auto_pause_on_battery` engages.
    pub battery_threshold: u32,
}

impl Default for Settings {
    fn default() -> Self {
        // Defaults preserve the historical behaviour: render uncapped, no
        // pausing. Only an explicit settings file opts into the new behaviour.
        Self {
            fps: 0,
            auto_pause_on_fullscreen: false,
            auto_pause_on_battery: false,
            battery_threshold: 20,
        }
    }
}

impl Settings {
    /// Load from `$XDG_CONFIG_HOME/mural/settings.json` (or `~/.config/...`).
    /// Any read/parse failure falls back to [`Settings::default`].
    pub fn load() -> Self {
        match Self::path().and_then(|p| std::fs::read_to_string(p).ok()) {
            Some(text) => Self::from_json(&text),
            None => {
                log::info!("[settings] no settings.json found — using defaults");
                Self::default()
            }
        }
    }

    fn path() -> Option<PathBuf> {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
        Some(base.join("mural").join("settings.json"))
    }

    fn from_json(text: &str) -> Self {
        let v: serde_json::Value = match serde_json::from_str(text) {
            Ok(v) => v,
            Err(e) => {
                log::warn!("[settings] parse error, using defaults: {e}");
                return Self::default();
            }
        };
        let d = Self::default();
        // `no_fullscreen_pause` is a legacy inverse override of the fullscreen
        // pause; honour it so a user who disabled pausing stays disabled.
        let no_fullscreen_pause = v["no_fullscreen_pause"].as_bool().unwrap_or(false);
        let s = Self {
            fps: v["fps"].as_u64().map(|n| n as u32).unwrap_or(d.fps),
            auto_pause_on_fullscreen: v["auto_pause_on_fullscreen"].as_bool().unwrap_or(d.auto_pause_on_fullscreen)
                && !no_fullscreen_pause,
            auto_pause_on_battery: v["auto_pause_on_battery"].as_bool().unwrap_or(d.auto_pause_on_battery),
            battery_threshold: v["battery_threshold"].as_u64().map(|n| n as u32).unwrap_or(d.battery_threshold),
        };
        log::info!(
            "[settings] fps={} auto_pause_on_fullscreen={} auto_pause_on_battery={} battery_threshold={}",
            s.fps, s.auto_pause_on_fullscreen, s.auto_pause_on_battery, s.battery_threshold
        );
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_when_empty() {
        let s = Settings::from_json("{}");
        assert_eq!(s.fps, 0);
        assert!(!s.auto_pause_on_fullscreen);
    }

    #[test]
    fn reads_fields() {
        let s = Settings::from_json(r#"{"fps":165,"auto_pause_on_fullscreen":true,"auto_pause_on_battery":true,"battery_threshold":15}"#);
        assert_eq!(s.fps, 165);
        assert!(s.auto_pause_on_fullscreen);
        assert!(s.auto_pause_on_battery);
        assert_eq!(s.battery_threshold, 15);
    }

    #[test]
    fn no_fullscreen_pause_overrides() {
        let s = Settings::from_json(r#"{"auto_pause_on_fullscreen":true,"no_fullscreen_pause":true}"#);
        assert!(!s.auto_pause_on_fullscreen, "legacy no_fullscreen_pause must win");
    }

    #[test]
    fn garbage_is_defaults() {
        let s = Settings::from_json("not json");
        assert_eq!(s.fps, 0);
    }
}
