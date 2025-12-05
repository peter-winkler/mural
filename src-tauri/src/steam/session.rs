//! Steam session management using steamcmd-rs
//!
//! This module provides a singleton SteamCMD session that authenticates once
//! at startup and maintains the connection for the lifetime of the application.
//!
//! ## Authentication Flow
//!
//! The session uses steamcmd-rs for authentication. If SteamCMD has cached
//! credentials from a previous login, authentication is fast (~8 seconds).
//! Otherwise, Steam Guard approval on your mobile device may be required.
//!
//! Once authenticated, the session stays active for all downloads without
//! re-authentication. Credentials are stored in the system keyring.

use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::RwLock;
use directories::BaseDirs;

pub use steamcmd_rs::{SteamCmd, Backend, PodmanConfig};

const WALLPAPER_ENGINE_APP_ID: u32 = 431960;

/// Authentication status for the Steam session
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthStatus {
    /// Not yet attempted authentication
    NotConnected,
    /// Currently attempting to authenticate (trying cached credentials)
    Connecting,
    /// Waiting for Steam Guard 2FA approval on mobile device
    WaitingFor2FA,
    /// Successfully authenticated
    Authenticated,
    /// Authentication failed
    Failed,
    /// Logged in anonymously (limited functionality)
    Anonymous,
}

impl Default for AuthStatus {
    fn default() -> Self {
        Self::NotConnected
    }
}

/// Manages the SteamCMD session lifecycle
pub struct SteamSession {
    /// The underlying SteamCMD instance
    steam: Arc<RwLock<Option<SteamCmd>>>,
    /// Whether to use podman backend (avoids Steam client conflicts)
    use_podman: bool,
    /// Current authentication status
    status: Arc<RwLock<AuthStatus>>,
    /// Error message if authentication failed
    error_message: Arc<RwLock<Option<String>>>,
    /// Username we're authenticated as (if any)
    username: Arc<RwLock<Option<String>>>,
    /// Whether we're using cached credentials (no 2FA needed)
    using_cached_auth: Arc<RwLock<bool>>,
}

impl SteamSession {
    /// Create a new Steam session manager
    ///
    /// By default, uses Podman backend to avoid conflicts with running Steam client.
    pub fn new() -> Self {
        Self {
            steam: Arc::new(RwLock::new(None)),
            use_podman: true, // Default to podman to avoid Steam conflicts
            status: Arc::new(RwLock::new(AuthStatus::NotConnected)),
            error_message: Arc::new(RwLock::new(None)),
            username: Arc::new(RwLock::new(None)),
            using_cached_auth: Arc::new(RwLock::new(false)),
        }
    }

    /// Create with native backend (may conflict with running Steam)
    pub fn with_native_backend() -> Self {
        Self {
            steam: Arc::new(RwLock::new(None)),
            use_podman: false,
            status: Arc::new(RwLock::new(AuthStatus::NotConnected)),
            error_message: Arc::new(RwLock::new(None)),
            username: Arc::new(RwLock::new(None)),
            using_cached_auth: Arc::new(RwLock::new(false)),
        }
    }

    /// Check if using podman backend
    pub fn is_podman(&self) -> bool {
        self.use_podman
    }

    /// Get the current authentication status
    pub async fn get_status(&self) -> AuthStatus {
        *self.status.read().await
    }

    /// Get the error message if authentication failed
    pub async fn get_error(&self) -> Option<String> {
        self.error_message.read().await.clone()
    }

    /// Get the username we're authenticated as
    pub async fn get_username(&self) -> Option<String> {
        self.username.read().await.clone()
    }

    /// Check if we have an active authenticated session
    pub async fn is_authenticated(&self) -> bool {
        let status = self.status.read().await;
        *status == AuthStatus::Authenticated
    }

    /// Check if we're using cached authentication (no 2FA required)
    pub async fn is_using_cached_auth(&self) -> bool {
        *self.using_cached_auth.read().await
    }

    /// Initialize and authenticate the Steam session
    ///
    /// This should be called once at application startup. It will:
    /// 1. Create a SteamCMD instance (using Podman or native backend)
    /// 2. Attempt to authenticate using stored credentials (tries cached first)
    /// 3. Update the status accordingly
    ///
    /// The authentication uses a two-phase approach:
    /// - Phase 1: Try cached credentials (fast, ~7-8 seconds, no 2FA)
    /// - Phase 2: Fall back to password login (may need Steam Guard approval)
    pub async fn initialize(&self) -> Result<()> {
        // Update status to connecting
        {
            let mut status = self.status.write().await;
            *status = AuthStatus::Connecting;
        }

        log::info!("Initializing SteamCMD session (podman: {})...", self.use_podman);

        // Create SteamCMD instance with appropriate backend
        let mut steam = if self.use_podman {
            log::info!("Using Podman backend for SteamCMD");
            match SteamCmd::with_podman(None).await {
                Ok(steam) => steam,
                Err(e) => {
                    log::error!("Failed to create Podman SteamCMD instance: {}", e);
                    let mut status = self.status.write().await;
                    *status = AuthStatus::Failed;
                    let mut error = self.error_message.write().await;
                    *error = Some(format!("Podman SteamCMD initialization failed: {}", e));
                    return Err(e);
                }
            }
        } else {
            log::info!("Using native SteamCMD backend");
            match SteamCmd::new().await {
                Ok(steam) => steam,
                Err(e) => {
                    log::error!("Failed to create SteamCMD instance: {}", e);
                    let mut status = self.status.write().await;
                    *status = AuthStatus::Failed;
                    let mut error = self.error_message.write().await;
                    *error = Some(format!("SteamCMD initialization failed: {}", e));
                    return Err(e);
                }
            }
        };

        log::info!("SteamCMD instance created, checking for stored credentials...");

        // Check if we have stored credentials (but don't authenticate yet - defer to download time)
        // This avoids blocking app startup waiting for Steam Guard mobile approval
        if steam.has_stored_credentials() {
            log::info!("Found stored credentials in keyring");

            // Load credentials to get username for display
            match steam.load_credentials() {
                Ok((username, _password)) => {
                    log::info!("Credentials available for user: {}", username);

                    // Store username for display purposes
                    {
                        let mut user = self.username.write().await;
                        *user = Some(username.clone());
                    }

                    // Mark as ready but not authenticated yet
                    // Authentication will happen on first download attempt
                    let mut status = self.status.write().await;
                    *status = AuthStatus::NotConnected;
                    log::info!("Steam session ready (authentication deferred to first download)");
                }
                Err(e) => {
                    log::warn!("Failed to load credentials: {}", e);
                    let mut status = self.status.write().await;
                    *status = AuthStatus::NotConnected;
                }
            }
        } else {
            log::info!("No stored credentials found, session not authenticated");
            let mut status = self.status.write().await;
            *status = AuthStatus::NotConnected;
        }

        // Store the steam instance
        {
            let mut steam_lock = self.steam.write().await;
            *steam_lock = Some(steam);
        }

        Ok(())
    }

    /// Authenticate with provided credentials
    ///
    /// This can be called to authenticate or re-authenticate with new credentials.
    /// If SteamCMD has cached credentials, authentication is fast. Otherwise,
    /// Steam Guard approval on your mobile device may be required.
    pub async fn authenticate(&self, username: &str, password: &str, store_credentials: bool) -> Result<()> {
        let mut steam_lock = self.steam.write().await;

        let steam = steam_lock.as_mut().ok_or_else(|| anyhow!("SteamCMD not initialized"))?;

        // Update status
        {
            let mut status = self.status.write().await;
            *status = AuthStatus::Connecting;
        }

        log::info!("Authenticating as {}...", username);

        // Attempt authentication (steamcmd-rs handles two-phase internally)
        match steam.authenticate(username, password, None).await {
            Ok(()) => {
                log::info!("Successfully authenticated as {}", username);

                // Store credentials if requested
                if store_credentials {
                    if let Err(e) = steam.store_credentials(username, password) {
                        log::warn!("Failed to store credentials: {}", e);
                    } else {
                        log::info!("Credentials stored in system keyring");
                    }
                }

                // Update state
                {
                    let mut status = self.status.write().await;
                    *status = AuthStatus::Authenticated;
                }
                {
                    let mut user = self.username.write().await;
                    *user = Some(username.to_string());
                }
                {
                    let mut error = self.error_message.write().await;
                    *error = None;
                }
                {
                    let mut cached = self.using_cached_auth.write().await;
                    *cached = true;
                }

                Ok(())
            }
            Err(e) => {
                let error_msg = e.to_string();
                log::error!("Authentication failed: {}", error_msg);

                // Check if it's a 2FA/Steam Guard related error
                if error_msg.contains("Steam Guard") || error_msg.contains("2FA") {
                    let mut status = self.status.write().await;
                    *status = AuthStatus::WaitingFor2FA;
                } else {
                    let mut status = self.status.write().await;
                    *status = AuthStatus::Failed;
                }
                let mut error = self.error_message.write().await;
                *error = Some(error_msg);

                Err(e)
            }
        }
    }

    /// Retry authentication with stored credentials
    ///
    /// Use this after approving Steam Guard on your mobile device to complete
    /// authentication without re-entering credentials.
    pub async fn retry_authentication(&self) -> Result<()> {
        let steam_lock = self.steam.read().await;
        let steam = steam_lock.as_ref().ok_or_else(|| anyhow!("SteamCMD not initialized"))?;

        // Check if we have stored credentials
        if !steam.has_stored_credentials() {
            return Err(anyhow!("No stored credentials found. Please authenticate with username and password first."));
        }

        // Load credentials
        let (username, password) = steam.load_credentials()?;
        drop(steam_lock); // Release read lock before calling authenticate

        log::info!("Retrying authentication for user: {}", username);
        self.authenticate(&username, &password, false).await
    }

    /// Disconnect the current session and clear authentication state
    ///
    /// This allows re-authentication with different credentials or
    /// forces a fresh login on next authenticate() call.
    pub async fn disconnect(&self) -> Result<()> {
        log::info!("Disconnecting Steam session...");

        // Clear auth state
        {
            let mut status = self.status.write().await;
            *status = AuthStatus::NotConnected;
        }
        {
            let mut user = self.username.write().await;
            *user = None;
        }
        {
            let mut error = self.error_message.write().await;
            *error = None;
        }
        {
            let mut cached = self.using_cached_auth.write().await;
            *cached = false;
        }

        // Close and recreate the steam session
        {
            let mut steam_lock = self.steam.write().await;
            if let Some(mut steam) = steam_lock.take() {
                if let Err(e) = steam.close().await {
                    log::warn!("Error closing SteamCMD session: {}", e);
                }
            }

            // Create a new SteamCMD instance
            match SteamCmd::new().await {
                Ok(steam) => {
                    *steam_lock = Some(steam);
                    log::info!("New SteamCMD session created");
                }
                Err(e) => {
                    log::error!("Failed to create new SteamCMD session: {}", e);
                    return Err(e);
                }
            }
        }

        Ok(())
    }

    /// Download a workshop item
    ///
    /// For podman backend, authentication happens during this call - user may need
    /// to approve Steam Guard on their mobile device if this is the first download.
    pub async fn download_workshop_item(&self, workshop_id: &str) -> Result<PathBuf> {
        // Update status to show we're connecting
        {
            let mut status = self.status.write().await;
            if *status == AuthStatus::NotConnected {
                *status = AuthStatus::WaitingFor2FA;
            }
        }

        let mut steam_lock = self.steam.write().await;
        let steam = steam_lock.as_mut().ok_or_else(|| anyhow!("SteamCMD not initialized"))?;

        // Check if we have stored credentials
        if !steam.has_stored_credentials() {
            return Err(anyhow!("Not authenticated. Please configure Steam credentials in Settings."));
        }

        log::info!("Downloading workshop item: {} (may require Steam Guard approval on first download)", workshop_id);

        // download_workshop_item returns Result<PathBuf> directly
        // For podman backend, this handles authentication internally using stored credentials
        let result = steam.download_workshop_item(WALLPAPER_ENGINE_APP_ID, workshop_id).await;

        // Update status based on result
        if result.is_ok() {
            let mut status = self.status.write().await;
            *status = AuthStatus::Authenticated;
        }

        result
    }

    /// Check if a workshop item is downloaded
    /// Checks all possible workshop locations (Steam client and SteamCMD)
    pub async fn is_item_downloaded(&self, workshop_id: &str) -> Result<bool> {
        // Check all possible locations, not just SteamCMD path
        let paths = self.get_all_workshop_paths(workshop_id);
        for path in paths {
            if path.exists() && path.is_dir() {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Get the path to a downloaded workshop item
    /// Checks both Steam client and SteamCMD download locations
    pub async fn get_item_path(&self, workshop_id: &str) -> Result<PathBuf> {
        // Check all possible workshop locations
        let paths = self.get_all_workshop_paths(workshop_id);

        for path in paths {
            if path.exists() && path.is_dir() {
                log::debug!("Found workshop item {} at {:?}", workshop_id, path);
                return Ok(path);
            }
        }

        Err(anyhow!("Workshop item not found locally: {}", workshop_id))
    }

    /// Get all possible workshop content paths for a given workshop ID
    /// Returns paths for both Steam client and SteamCMD locations
    fn get_all_workshop_paths(&self, workshop_id: &str) -> Vec<PathBuf> {
        let base = BaseDirs::new()
            .map(|d| d.home_dir().to_path_buf())
            .unwrap_or_else(|| PathBuf::from("/home"));

        let app_id = WALLPAPER_ENGINE_APP_ID.to_string();

        vec![
            // Steam client location (most common for existing wallpapers)
            base.join(".steam")
                .join("steam")
                .join("steamapps")
                .join("workshop")
                .join("content")
                .join(&app_id)
                .join(workshop_id),
            // SteamCMD location (for new downloads via steamcmd-rs)
            base.join(".steam")
                .join("steamcmd")
                .join("steamapps")
                .join("workshop")
                .join("content")
                .join(&app_id)
                .join(workshop_id),
            // Alternative Steam location
            base.join(".local")
                .join("share")
                .join("Steam")
                .join("steamapps")
                .join("workshop")
                .join("content")
                .join(&app_id)
                .join(workshop_id),
        ]
    }

    /// Get the workshop content path for a given workshop ID (SteamCMD location)
    fn get_workshop_path(&self, workshop_id: &str) -> PathBuf {
        // SteamCMD downloads to ~/.steam/steamcmd/steamapps/workshop/content/<app_id>/<workshop_id>
        let base = BaseDirs::new()
            .map(|d| d.home_dir().to_path_buf())
            .unwrap_or_else(|| PathBuf::from("/home"));

        base.join(".steam")
            .join("steamcmd")
            .join("steamapps")
            .join("workshop")
            .join("content")
            .join(WALLPAPER_ENGINE_APP_ID.to_string())
            .join(workshop_id)
    }

    /// List all downloaded workshop items
    pub async fn list_downloaded_items(&self) -> Result<Vec<String>> {
        let content_dir = self.get_workshop_content_dir();

        if !content_dir.exists() {
            return Ok(Vec::new());
        }

        let mut items = Vec::new();
        for entry in std::fs::read_dir(content_dir)? {
            let entry = entry?;
            if entry.path().is_dir() {
                if let Some(name) = entry.file_name().to_str() {
                    items.push(name.to_string());
                }
            }
        }

        Ok(items)
    }

    /// Get the workshop content directory
    fn get_workshop_content_dir(&self) -> PathBuf {
        let base = BaseDirs::new()
            .map(|d| d.home_dir().to_path_buf())
            .unwrap_or_else(|| PathBuf::from("/home"));

        base.join(".steam")
            .join("steamcmd")
            .join("steamapps")
            .join("workshop")
            .join("content")
            .join(WALLPAPER_ENGINE_APP_ID.to_string())
    }

    /// Delete a downloaded workshop item from all locations
    /// Returns the number of directories deleted
    pub async fn delete_workshop_item(&self, workshop_id: &str) -> Result<u32> {
        let paths = self.get_all_workshop_paths(workshop_id);
        let mut deleted = 0;

        for path in paths {
            if path.exists() && path.is_dir() {
                log::info!("Deleting workshop item directory: {:?}", path);
                match std::fs::remove_dir_all(&path) {
                    Ok(_) => {
                        log::info!("Successfully deleted: {:?}", path);
                        deleted += 1;
                    }
                    Err(e) => {
                        log::warn!("Failed to delete {:?}: {}", path, e);
                    }
                }
            }
        }

        if deleted > 0 {
            log::info!(
                "Deleted {} location(s) for workshop item {}",
                deleted,
                workshop_id
            );
        } else {
            log::info!(
                "No local files found for workshop item {}",
                workshop_id
            );
        }

        Ok(deleted)
    }

    /// Check if credentials are stored
    pub async fn has_stored_credentials(&self) -> bool {
        let steam_lock = self.steam.read().await;
        if let Some(steam) = steam_lock.as_ref() {
            steam.has_stored_credentials()
        } else {
            false
        }
    }

    /// Store credentials in the system keyring
    pub async fn store_credentials(&self, username: &str, password: &str) -> Result<()> {
        let steam_lock = self.steam.read().await;
        let steam = steam_lock.as_ref().ok_or_else(|| anyhow!("SteamCMD not initialized"))?;

        steam.store_credentials(username, password)?;
        log::info!("Credentials stored for user: {}", username);
        Ok(())
    }

    /// Delete stored credentials
    pub async fn delete_credentials(&self) -> Result<()> {
        let steam_lock = self.steam.read().await;
        let steam = steam_lock.as_ref().ok_or_else(|| anyhow!("SteamCMD not initialized"))?;

        steam.delete_credentials()?;
        log::info!("Credentials deleted from keyring");
        Ok(())
    }

    /// Close the session gracefully
    pub async fn close(&self) {
        let mut steam_lock = self.steam.write().await;
        if let Some(mut steam) = steam_lock.take() {
            log::info!("Closing SteamCMD session...");
            if let Err(e) = steam.close().await {
                log::warn!("Error closing SteamCMD session: {}", e);
            }
            log::info!("SteamCMD session closed");
        }
    }

    /// Check if SteamCMD is available on the system
    pub fn is_steamcmd_available() -> bool {
        // Check common SteamCMD locations
        if let Some(base_dirs) = BaseDirs::new() {
            let home = base_dirs.home_dir();
            let paths = [
                home.join(".steam/steamcmd/steamcmd.sh"),
                home.join("steamcmd/steamcmd.sh"),
                home.join(".local/share/steamcmd/steamcmd.sh"),
            ];
            for path in paths {
                if path.exists() {
                    return true;
                }
            }
        }

        // Check system paths
        PathBuf::from("/usr/bin/steamcmd").exists() ||
        PathBuf::from("/usr/local/bin/steamcmd").exists()
    }
}

impl Default for SteamSession {
    fn default() -> Self {
        Self::new()
    }
}

/// Serializable auth status info for frontend
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuthStatusInfo {
    pub status: AuthStatus,
    pub username: Option<String>,
    pub error: Option<String>,
    /// Whether we're using cached authentication (no 2FA required for future logins)
    pub using_cached_auth: bool,
    /// Whether credentials are stored in the system keyring
    pub has_stored_credentials: bool,
}
