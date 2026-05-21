use anyhow::{Context, Result};
use directories::BaseDirs;
use std::path::PathBuf;

/// Handles Steam authentication by detecting existing Steam installation
pub struct SteamAuth {
    steam_path: Option<PathBuf>,
}

impl SteamAuth {
    pub fn new() -> Self {
        Self {
            steam_path: Self::find_steam_path(),
        }
    }

    /// Find the Steam installation path
    fn find_steam_path() -> Option<PathBuf> {
        let base_dirs = BaseDirs::new()?;
        let home = base_dirs.home_dir();

        // Common Steam installation paths on Linux
        let possible_paths = vec![
            home.join(".steam/steam"),
            home.join(".local/share/Steam"),
            PathBuf::from("/usr/share/steam"),
        ];

        for path in possible_paths {
            if path.exists() {
                log::info!("Found Steam installation at: {:?}", path);
                return Some(path);
            }
        }

        log::warn!("Steam installation not found");
        None
    }

    /// Check if Steam is installed
    pub fn is_steam_installed(&self) -> bool {
        self.steam_path.is_some()
    }

    /// Get the Steam installation path
    #[allow(dead_code)]
    pub fn get_steam_path(&self) -> Option<&PathBuf> {
        self.steam_path.as_ref()
    }

    /// Get the workshop content directory
    #[allow(dead_code)]
    pub fn get_workshop_path(&self) -> Result<PathBuf> {
        let steam_path = self
            .steam_path
            .as_ref()
            .context("Steam is not installed")?;

        let workshop_path = steam_path.join("steamapps/workshop/content/431960");

        Ok(workshop_path)
    }

    /// Get the SteamCMD path if available
    pub fn get_steamcmd_path(&self) -> Option<PathBuf> {
        let base_dirs = BaseDirs::new()?;
        let home = base_dirs.home_dir();

        // Check common SteamCMD locations
        let possible_paths = vec![
            home.join(".steam/steamcmd/steamcmd.sh"),
            home.join("steamcmd/steamcmd.sh"),
            home.join(".local/share/steamcmd/steamcmd.sh"),
            PathBuf::from("/usr/bin/steamcmd"),
            PathBuf::from("/usr/local/bin/steamcmd"),
        ];

        for path in possible_paths {
            if path.exists() {
                log::info!("Found SteamCMD at: {:?}", path);
                return Some(path);
            }
        }

        log::warn!("SteamCMD not found");
        None
    }

    /// Check if SteamCMD is available
    pub fn is_steamcmd_available(&self) -> bool {
        self.get_steamcmd_path().is_some()
    }
}

impl Default for SteamAuth {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_steam_detection() {
        let auth = SteamAuth::new();
        println!("Steam installed: {}", auth.is_steam_installed());
        println!("SteamCMD available: {}", auth.is_steamcmd_available());
    }
}
