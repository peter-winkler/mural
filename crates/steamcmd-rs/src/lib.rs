/*!
# steamcmd-rs

A Rust wrapper for SteamCMD with persistent authentication support.

## Features

- **Persistent Authentication**: Uses system keyring for secure credential storage
- **Cached Login Support**: Automatically uses cached Steam credentials when available
- **Anonymous Login**: Access public content without credentials
- **Async/Await**: Built on tokio for async operations
- **Workshop Downloads**: Download Steam Workshop items with progress callbacks
- **App Management**: Install, update, and manage game servers
- **Beta Branches**: Install beta versions of apps
- **Depot Downloads**: Download specific depots for modding
- **Script Execution**: Run batch scripts for automation
- **Process Management**: Clean session lifecycle management

## Example

```no_run
use steamcmd_rs::SteamCmd;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Initialize SteamCMD
    let mut steam = SteamCmd::new().await?;

    // Authenticate (tries cached credentials first)
    steam.authenticate("username", "password", None).await?;

    // Download a workshop item
    let path = steam.download_workshop_item(431960, "123456").await?;
    println!("Downloaded to: {:?}", path);

    // Clean shutdown
    steam.close().await?;

    Ok(())
}
```

## Anonymous Login Example

```no_run
use steamcmd_rs::SteamCmd;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut steam = SteamCmd::new().await?;

    // Login anonymously for public content
    steam.login_anonymous().await?;

    // Install a game server (CS2 dedicated server)
    let result = steam.app_update(730, None).await?;
    println!("Installed: {:?}", result);

    steam.close().await?;
    Ok(())
}
```

## App Management Example

```no_run
use steamcmd_rs::{SteamCmd, AppUpdateOptions};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut steam = SteamCmd::new().await?;
    steam.login_anonymous().await?;

    // Install with validation and beta branch
    let options = AppUpdateOptions::new()
        .validate()
        .beta("experimental");

    let result = steam.app_update(730, Some(options)).await?;

    // Check app info
    let info = steam.app_info(730).await?;
    println!("App: {} - Branches: {:?}", info.name, info.branches);

    steam.close().await?;
    Ok(())
}
```
*/

pub mod apps;
mod auth;
mod credentials;
mod output;
pub mod podman;
pub mod script;
mod session;
pub mod workshop;
mod host;

use anyhow::{anyhow, Context, Result};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub use apps::{AppUpdateOptions, AppUpdateResult, Apps, DepotDownloadOptions, DepotDownloadResult};
pub use auth::Authenticator;
pub use credentials::CredentialManager;
pub use output::{
    AppInfo, AppStatus, AppUpdateState, AuthState, DownloadProgress, DownloadState,
    InstalledApp, WorkshopStatus,
};
pub use podman::{PodmanConfig, PodmanSession};
pub use script::{ScriptBuilder, ScriptResult, Scripts};
pub use session::Session;
pub use workshop::{DownloadResult, Workshop, WorkshopBuildOptions, WorkshopBuildResult};

/// Backend mode for SteamCMD
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    /// Native SteamCMD (interactive session)
    Native,
    /// Podman container (isolated, avoids Steam client conflicts)
    Podman,
}

impl Default for Backend {
    fn default() -> Self {
        Backend::Native
    }
}

/// Main SteamCMD wrapper
pub struct SteamCmd {
    session: Option<Session>,
    podman: Option<PodmanSession>,
    backend: Backend,
    auth: Authenticator,
    credentials: CredentialManager,
}

impl SteamCmd {
    /// Create a new SteamCMD instance using native backend
    ///
    /// This will:
    /// 1. Locate the SteamCMD executable
    /// 2. Start a SteamCMD session
    /// 3. Initialize credential management
    ///
    /// # Default Paths
    /// - SteamCMD: `~/.steam/steamcmd/steamcmd.sh`
    /// - Install directory: `~/.local/share/Steam`
    pub async fn new() -> Result<Self> {
        let home = std::env::var("HOME").context("HOME environment variable not set")?;

        let steamcmd_path = PathBuf::from(&home)
            .join(".steam/steamcmd/steamcmd.sh");

        let install_dir = PathBuf::from(&home)
            .join(".local/share/Steam");

        Self::with_paths(steamcmd_path, install_dir).await
    }

    /// Create a new SteamCMD instance using Podman backend
    ///
    /// This runs SteamCMD inside a container, which avoids conflicts
    /// with a running Steam client on the host system.
    ///
    /// # Arguments
    /// * `config` - Optional Podman configuration. Uses defaults if None.
    pub async fn with_podman(config: Option<PodmanConfig>) -> Result<Self> {
        let config = config.unwrap_or_default();
        let podman = PodmanSession::new(config).await?;
        let credentials = CredentialManager::new()
            .context("Failed to initialize credential manager")?;

        Ok(Self {
            session: None,
            podman: Some(podman),
            backend: Backend::Podman,
            auth: Authenticator::new(),
            credentials,
        })
    }

    /// Create a new SteamCMD instance with custom paths (native backend)
    ///
    /// # Arguments
    /// * `steamcmd_path` - Path to steamcmd executable
    /// * `install_dir` - Directory for Steam installation and downloads
    pub async fn with_paths(
        steamcmd_path: impl AsRef<Path>,
        install_dir: impl AsRef<Path>,
    ) -> Result<Self> {
        let session = Session::new(steamcmd_path, install_dir).await?;
        let auth = Authenticator::new();
        let credentials = CredentialManager::new()
            .context("Failed to initialize credential manager")?;

        Ok(Self {
            session: Some(session),
            podman: None,
            backend: Backend::Native,
            auth,
            credentials,
        })
    }

    /// Get the current backend mode
    pub fn backend(&self) -> Backend {
        self.backend
    }

    /// Authenticate with Steam
    ///
    /// This method implements a two-phase authentication approach:
    /// 1. Try cached credentials first
    /// 2. Fall back to password login if needed
    ///
    /// # Arguments
    /// * `username` - Steam username
    /// * `password` - Steam password
    /// * `two_factor` - Optional 2FA code
    ///
    /// # Returns
    /// Ok(()) if authentication succeeds
    pub async fn authenticate(
        &mut self,
        username: &str,
        password: &str,
        two_factor: Option<&str>,
    ) -> Result<()> {
        match self.backend {
            Backend::Native => {
                let session = self.session.as_mut()
                    .ok_or_else(|| anyhow!("Native session not initialized"))?;
                self.auth.authenticate(session, username, password, two_factor).await
            }
            Backend::Podman => {
                let podman = self.podman.as_mut()
                    .ok_or_else(|| anyhow!("Podman session not initialized"))?;
                podman.authenticate(username, password, two_factor).await
            }
        }
    }

    /// Store credentials in system keyring
    ///
    /// This allows future sessions to use cached authentication.
    pub fn store_credentials(&self, username: &str, password: &str) -> Result<()> {
        self.credentials.store(username, password)
    }

    /// Load credentials from system keyring
    ///
    /// # Returns
    /// (username, password) tuple if credentials exist
    pub fn load_credentials(&self) -> Result<(String, String)> {
        self.credentials.retrieve()
    }

    /// Check if credentials are stored
    pub fn has_stored_credentials(&self) -> bool {
        self.credentials.has_credentials()
    }

    /// Delete stored credentials
    pub fn delete_credentials(&self) -> Result<()> {
        self.credentials.delete()
    }

    /// Check if currently authenticated
    pub fn is_authenticated(&self) -> bool {
        match self.backend {
            Backend::Native => self.auth.is_authenticated(),
            Backend::Podman => self.podman.as_ref().map(|p| p.is_authenticated()).unwrap_or(false),
        }
    }

    /// Download a Steam Workshop item
    ///
    /// # Arguments
    /// * `app_id` - Steam app ID (e.g., 431960 for Wallpaper Engine)
    /// * `workshop_id` - Workshop item ID
    ///
    /// # Returns
    /// Path to the downloaded item
    ///
    /// # Requires
    /// Must be authenticated before calling this method (for native backend)
    /// For podman backend, credentials are loaded from keyring automatically
    pub async fn download_workshop_item(
        &mut self,
        app_id: u32,
        workshop_id: &str,
    ) -> Result<PathBuf> {
        match self.backend {
            Backend::Native => {
                if !self.is_authenticated() {
                    return Err(anyhow!("Not authenticated. Call authenticate() first."));
                }

                let session = self.session.as_mut()
                    .ok_or_else(|| anyhow!("Native session not initialized"))?;

                let cmd = format!("workshop_download_item {} {} validate", app_id, workshop_id);
                session.send_command(&cmd).await?;

                let path = session
                    .wait_for_download(workshop_id, Duration::from_secs(120))
                    .await?;

                Ok(path)
            }
            Backend::Podman => {
                // For podman, we need credentials for each download
                let (username, password) = self.credentials.retrieve()
                    .context("No stored credentials. Call store_credentials() first.")?;

                let podman = self.podman.as_mut()
                    .ok_or_else(|| anyhow!("Podman session not initialized"))?;

                podman.download_workshop_item(app_id, workshop_id, &username, &password).await
            }
        }
    }

    // ==================== NEW FEATURES ====================

    /// Login anonymously
    ///
    /// Use this for public content that doesn't require authentication,
    /// such as many dedicated game servers.
    pub async fn login_anonymous(&mut self) -> Result<()> {
        match self.backend {
            Backend::Native => {
                let session = self.session.as_mut()
                    .ok_or_else(|| anyhow!("Native session not initialized"))?;
                self.auth.login_anonymous(session).await
            }
            Backend::Podman => {
                let podman = self.podman.as_mut()
                    .ok_or_else(|| anyhow!("Podman session not initialized"))?;
                podman.login_anonymous().await
            }
        }
    }

    /// Check if logged in anonymously
    pub fn is_anonymous(&self) -> bool {
        match self.backend {
            Backend::Native => self.auth.is_anonymous(),
            Backend::Podman => self.podman.as_ref().map(|p| p.is_anonymous()).unwrap_or(false),
        }
    }

    /// Install or update an app
    ///
    /// # Arguments
    /// * `app_id` - Steam App ID to install/update
    /// * `options` - Optional update options (validation, beta branch, etc.)
    ///
    /// # Note
    /// This method only works with the native backend.
    ///
    /// # Example
    /// ```ignore
    /// // Install CS2 dedicated server with validation
    /// let result = steam.app_update(730, Some(AppUpdateOptions::new().validate())).await?;
    /// ```
    pub async fn app_update(
        &mut self,
        app_id: u32,
        options: Option<AppUpdateOptions>,
    ) -> Result<AppUpdateResult> {
        if self.backend == Backend::Podman {
            return Err(anyhow!("app_update is not supported with Podman backend"));
        }
        if !self.is_authenticated() {
            return Err(anyhow!("Not authenticated. Call authenticate() or login_anonymous() first."));
        }
        let session = self.session.as_mut().ok_or_else(|| anyhow!("Session not initialized"))?;
        Apps::update(session, app_id, options, Duration::from_secs(3600)).await
    }

    /// Install or update an app with progress callback (native backend only)
    pub async fn app_update_with_progress<F>(
        &mut self,
        app_id: u32,
        options: Option<AppUpdateOptions>,
        progress_callback: F,
    ) -> Result<AppUpdateResult>
    where
        F: Fn(DownloadProgress) + Send + Sync,
    {
        if self.backend == Backend::Podman {
            return Err(anyhow!("app_update_with_progress is not supported with Podman backend"));
        }
        if !self.is_authenticated() {
            return Err(anyhow!("Not authenticated. Call authenticate() or login_anonymous() first."));
        }
        let session = self.session.as_mut().ok_or_else(|| anyhow!("Session not initialized"))?;
        Apps::update_with_progress(session, app_id, options, Duration::from_secs(3600), progress_callback).await
    }

    /// Get app information (native backend only)
    ///
    /// Returns metadata about an app including name, depots, and available branches.
    pub async fn app_info(&mut self, app_id: u32) -> Result<AppInfo> {
        if self.backend == Backend::Podman {
            return Err(anyhow!("app_info is not supported with Podman backend"));
        }
        let session = self.session.as_mut().ok_or_else(|| anyhow!("Session not initialized"))?;
        Apps::info(session, app_id).await
    }

    /// List installed apps (native backend only)
    pub async fn apps_installed(&mut self) -> Result<Vec<InstalledApp>> {
        if self.backend == Backend::Podman {
            return Err(anyhow!("apps_installed is not supported with Podman backend"));
        }
        let session = self.session.as_mut().ok_or_else(|| anyhow!("Session not initialized"))?;
        Apps::installed(session).await
    }

    /// Check app status (native backend only)
    pub async fn app_status(&mut self, app_id: u32) -> Result<AppStatus> {
        if self.backend == Backend::Podman {
            return Err(anyhow!("app_status is not supported with Podman backend"));
        }
        let session = self.session.as_mut().ok_or_else(|| anyhow!("Session not initialized"))?;
        Apps::status(session, app_id).await
    }

    /// Download a specific depot (native backend only)
    ///
    /// Useful for downloading older versions or specific platform content.
    pub async fn download_depot(
        &mut self,
        app_id: u32,
        depot_id: u32,
        options: Option<DepotDownloadOptions>,
    ) -> Result<DepotDownloadResult> {
        if self.backend == Backend::Podman {
            return Err(anyhow!("download_depot is not supported with Podman backend"));
        }
        if !self.is_authenticated() {
            return Err(anyhow!("Not authenticated. Call authenticate() first."));
        }
        let session = self.session.as_mut().ok_or_else(|| anyhow!("Session not initialized"))?;
        Apps::download_depot(session, app_id, depot_id, options, Duration::from_secs(3600)).await
    }

    /// Create a backup of an installed app (native backend only)
    pub async fn app_backup(
        &mut self,
        app_id: u32,
        backup_path: impl AsRef<Path>,
        max_size_mb: Option<u32>,
    ) -> Result<PathBuf> {
        if self.backend == Backend::Podman {
            return Err(anyhow!("app_backup is not supported with Podman backend"));
        }
        let session = self.session.as_mut().ok_or_else(|| anyhow!("Session not initialized"))?;
        Apps::backup(session, app_id, backup_path, max_size_mb).await
    }

    /// Get workshop status for an app (native backend only)
    pub async fn workshop_status(&mut self, app_id: u32) -> Result<WorkshopStatus> {
        if self.backend == Backend::Podman {
            return Err(anyhow!("workshop_status is not supported with Podman backend"));
        }
        let session = self.session.as_mut().ok_or_else(|| anyhow!("Session not initialized"))?;
        let mut workshop = Workshop::new(session);
        workshop.status(app_id).await
    }

    /// Download a workshop item with progress callback (native backend only)
    pub async fn download_workshop_item_with_progress<F>(
        &mut self,
        app_id: u32,
        workshop_id: &str,
        progress_callback: F,
    ) -> Result<DownloadResult>
    where
        F: Fn(DownloadProgress) + Send + Sync,
    {
        if self.backend == Backend::Podman {
            return Err(anyhow!("download_workshop_item_with_progress is not supported with Podman backend"));
        }
        if !self.is_authenticated() {
            return Err(anyhow!("Not authenticated. Call authenticate() first."));
        }
        let session = self.session.as_mut().ok_or_else(|| anyhow!("Session not initialized"))?;
        let mut workshop = Workshop::new(session);
        workshop.download_item_with_progress(app_id, workshop_id, progress_callback).await
    }

    /// Build and upload a workshop item (native backend only)
    pub async fn workshop_build(&mut self, config_file: impl AsRef<Path>) -> Result<WorkshopBuildResult> {
        if self.backend == Backend::Podman {
            return Err(anyhow!("workshop_build is not supported with Podman backend"));
        }
        if !self.is_authenticated() || self.is_anonymous() {
            return Err(anyhow!("Must be authenticated with a Steam account to build workshop items."));
        }
        let session = self.session.as_mut().ok_or_else(|| anyhow!("Session not initialized"))?;
        let mut workshop = Workshop::new(session);
        workshop.build_item(config_file).await
    }

    /// Execute a script file (native backend only)
    pub async fn run_script(&mut self, script_path: impl AsRef<Path>) -> Result<ScriptResult> {
        if self.backend == Backend::Podman {
            return Err(anyhow!("run_script is not supported with Podman backend"));
        }
        let session = self.session.as_mut().ok_or_else(|| anyhow!("Session not initialized"))?;
        Scripts::run_file(session, script_path, Duration::from_secs(3600)).await
    }

    /// Execute a script from a builder (native backend only)
    pub async fn run_script_builder(&mut self, builder: &ScriptBuilder) -> Result<ScriptResult> {
        if self.backend == Backend::Podman {
            return Err(anyhow!("run_script_builder is not supported with Podman backend"));
        }
        let session = self.session.as_mut().ok_or_else(|| anyhow!("Session not initialized"))?;
        Scripts::run_builder(session, builder, Duration::from_secs(3600)).await
    }

    /// Get access to the underlying session for advanced usage (native backend only)
    ///
    /// Returns None if using Podman backend
    pub fn session_mut(&mut self) -> Option<&mut Session> {
        self.session.as_mut()
    }

    /// Close the SteamCMD session gracefully
    pub async fn close(&mut self) -> Result<()> {
        match self.backend {
            Backend::Native => {
                if let Some(session) = self.session.as_mut() {
                    session.close().await?;
                }
            }
            Backend::Podman => {
                if let Some(podman) = self.podman.as_mut() {
                    podman.close().await?;
                }
            }
        }
        self.auth.clear();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_credential_storage() {
        let creds = CredentialManager::new().unwrap();

        // Store test credentials
        creds.store("test_user", "test_pass").unwrap();
        assert!(creds.has_credentials());

        // Retrieve and verify
        let (username, password) = creds.retrieve().unwrap();
        assert_eq!(username, "test_user");
        assert_eq!(password, "test_pass");

        // Clean up
        creds.delete().unwrap();
        assert!(!creds.has_credentials());
    }
}
