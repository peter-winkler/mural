//! Podman-based SteamCMD backend
//!
//! This module provides an alternative backend that runs SteamCMD inside a Podman container.
//! This avoids conflicts with a running Steam client on the host system.
//!
//! ## Architecture
//! Uses a persistent container approach:
//! - A long-running container is started with `sleep infinity`
//! - Commands are executed via `podman exec`
//! - Credentials are cached in the volume, so subsequent logins are fast
//!
//! ## Container Setup
//! Uses the official `steamcmd/steamcmd` image with:
//! - `steamcmd-cache` volume for credentials/config persistence
//! - Bind mount for workshop downloads to host Steam directory

use anyhow::{anyhow, Context, Result};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, BufReader};

const CONTAINER_IMAGE: &str = "docker.io/steamcmd/steamcmd:latest";
const CACHE_VOLUME: &str = "steamcmd-cache";
const CONTAINER_NAME: &str = "steamcmd-session";

/// Configuration for the Podman backend
#[derive(Debug, Clone)]
pub struct PodmanConfig {
    /// Path to podman executable (default: "podman")
    pub podman_path: PathBuf,
    /// Container image to use
    pub image: String,
    /// Volume name for credential cache
    pub cache_volume: String,
    /// Container name for the persistent session
    pub container_name: String,
    /// Host path for workshop downloads
    pub workshop_host_path: PathBuf,
    /// Container path for workshop downloads
    pub workshop_container_path: PathBuf,
    /// Force Windows platform type (for Wallpaper Engine)
    pub force_windows_platform: bool,
}

impl Default for PodmanConfig {
    fn default() -> Self {
        let home = std::env::var("HOME").unwrap_or_else(|_| "/home".to_string());

        Self {
            podman_path: PathBuf::from("podman"),
            image: CONTAINER_IMAGE.to_string(),
            cache_volume: CACHE_VOLUME.to_string(),
            container_name: CONTAINER_NAME.to_string(),
            workshop_host_path: PathBuf::from(&home)
                .join(".steam/steam/steamapps/workshop"),
            workshop_container_path: PathBuf::from("/root/.local/share/Steam/steamapps/workshop"),
            force_windows_platform: true,
        }
    }
}

impl PodmanConfig {
    /// Create a new config with default values
    pub fn new() -> Self {
        Self::default()
    }

    /// Set custom workshop host path
    pub fn workshop_path(mut self, path: impl AsRef<Path>) -> Self {
        self.workshop_host_path = path.as_ref().to_path_buf();
        self
    }

    /// Set custom container image
    pub fn image(mut self, image: impl Into<String>) -> Self {
        self.image = image.into();
        self
    }
}

/// Podman-based SteamCMD session with persistent container
///
/// Uses a long-running container that stays alive between commands:
/// - Container runs `sleep infinity` to stay alive
/// - Commands executed via `podman exec`
/// - Credentials cached in volume for fast subsequent logins
pub struct PodmanSession {
    config: PodmanConfig,
    authenticated: bool,
    anonymous: bool,
    username: Option<String>,
    password: Option<String>,
    container_running: bool,
}

impl PodmanSession {
    /// Create a new Podman session
    pub async fn new(config: PodmanConfig) -> Result<Self> {
        // Verify podman is available
        let output = crate::host::command(&config.podman_path, None)
            .arg("--version")
            .output()
            .await
            .context("Failed to run podman. Is it installed?")?;

        if !output.status.success() {
            return Err(anyhow!("Podman not available"));
        }

        // Create workshop directory if it doesn't exist
        tokio::fs::create_dir_all(&config.workshop_host_path)
            .await
            .context("Failed to create workshop directory")?;

        log::info!("Podman session initialized");
        log::info!("Workshop path: {:?}", config.workshop_host_path);

        let mut session = Self {
            config,
            authenticated: false,
            anonymous: false,
            username: None,
            password: None,
            container_running: false,
        };

        // Start the persistent container
        session.ensure_container_running().await?;

        Ok(session)
    }

    /// Create with default configuration
    pub async fn with_defaults() -> Result<Self> {
        Self::new(PodmanConfig::default()).await
    }

    /// Check if the container image exists locally
    pub async fn is_image_available(&self) -> bool {
        crate::host::command(&self.config.podman_path, None)
            .args(["image", "exists", &self.config.image])
            .status()
            .await
            .map(|s| s.success())
            .unwrap_or(false)
    }

    /// Pull the container image
    pub async fn pull_image(&self) -> Result<()> {
        log::info!("Pulling container image: {}", self.config.image);

        let output = crate::host::command(&self.config.podman_path, None)
            .args(["pull", &self.config.image])
            .output()
            .await
            .context("Failed to pull container image")?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(anyhow!("Failed to pull image: {}", stderr));
        }

        log::info!("Image pulled successfully");
        Ok(())
    }

    /// Ensure the image is available (pull if necessary)
    pub async fn ensure_image(&self) -> Result<()> {
        if !self.is_image_available().await {
            self.pull_image().await?;
        }
        Ok(())
    }

    /// Check if the persistent container is running
    async fn is_container_running(&self) -> bool {
        crate::host::command(&self.config.podman_path, None)
            .args(["container", "inspect", "-f", "{{.State.Running}}", &self.config.container_name])
            .output()
            .await
            .map(|o| String::from_utf8_lossy(&o.stdout).trim() == "true")
            .unwrap_or(false)
    }

    /// Stop and remove any existing container
    async fn cleanup_container(&self) {
        let _ = crate::host::command(&self.config.podman_path, None)
            .args(["rm", "-f", &self.config.container_name])
            .output()
            .await;
    }

    /// Ensure the persistent container is running
    async fn ensure_container_running(&mut self) -> Result<()> {
        if self.is_container_running().await {
            log::debug!("Container {} already running", self.config.container_name);
            self.container_running = true;
            return Ok(());
        }

        self.ensure_image().await?;
        self.cleanup_container().await;

        log::info!("Starting persistent steamcmd container...");

        // Start container with sleep infinity so it stays alive
        let status = crate::host::command(&self.config.podman_path, None)
            .args([
                "run", "-d",
                "--name", &self.config.container_name,
                "-v", &format!("{}:/root/.local/share/Steam:Z", self.config.cache_volume),
                "-v", &format!(
                    "{}:{}:Z",
                    self.config.workshop_host_path.display(),
                    self.config.workshop_container_path.display()
                ),
                "--entrypoint", "/bin/bash",
                &self.config.image,
                "-c", "sleep infinity",
            ])
            .status()
            .await
            .context("Failed to start container")?;

        if !status.success() {
            return Err(anyhow!("Failed to start persistent container"));
        }

        // Give it a moment to start
        tokio::time::sleep(tokio::time::Duration::from_millis(500)).await;

        self.container_running = true;
        log::info!("Persistent container started: {}", self.config.container_name);
        Ok(())
    }

    /// Execute steamcmd command in the container
    async fn exec_steamcmd(&self, args: &[&str]) -> Result<(bool, String)> {
        let mut cmd_args = vec!["exec", &self.config.container_name, "steamcmd"];

        // Add platform type if needed
        if self.config.force_windows_platform {
            cmd_args.push("+@sSteamCmdForcePlatformType");
            cmd_args.push("windows");
        }

        // Add all provided args
        cmd_args.extend(args);

        // Always end with quit
        cmd_args.push("+quit");

        log::info!("Executing steamcmd: {:?}", cmd_args);

        let mut child = crate::host::command(&self.config.podman_path, None)
            .args(&cmd_args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context("Failed to exec steamcmd")?;

        let stdout = child.stdout.take().ok_or_else(|| anyhow!("Failed to get stdout"))?;
        let stderr = child.stderr.take().ok_or_else(|| anyhow!("Failed to get stderr"))?;

        // Read output
        let mut output_lines = Vec::new();
        let mut stdout_reader = BufReader::new(stdout).lines();
        let mut stderr_reader = BufReader::new(stderr).lines();

        // Read stdout
        while let Ok(Some(line)) = stdout_reader.next_line().await {
            log::debug!("[steamcmd] {}", line);
            output_lines.push(line);
        }

        // Read stderr
        while let Ok(Some(line)) = stderr_reader.next_line().await {
            log::debug!("[steamcmd stderr] {}", line);
            output_lines.push(line);
        }

        let status = child.wait().await?;
        let output = output_lines.join("\n");

        // Check for success indicators
        let success = status.success() ||
            output.contains("Logged in OK") ||
            output.contains("OK") && output.contains("Waiting for user info") ||
            output.contains("Success. Downloaded item") ||
            output.contains("using cached credentials");

        // Check for failures
        let failed = output.contains("FAILED") ||
            output.contains("Invalid Password") ||
            (output.contains("ERROR") && !output.contains("ERROR! Timeout"));

        Ok((!failed && success, output))
    }

    /// Authenticate with Steam credentials
    ///
    /// Uses cached credentials if available. First login may require Steam Guard approval.
    pub async fn authenticate(
        &mut self,
        username: &str,
        password: &str,
        _two_factor: Option<&str>,
    ) -> Result<()> {
        self.ensure_container_running().await?;

        log::info!("Authenticating as {}...", username);

        // First try with just username to use cached credentials
        log::info!("Trying cached credentials...");
        let (success, output) = self.exec_steamcmd(&[
            &format!("+login {}", username),
        ]).await?;

        if success || output.contains("using cached credentials") ||
           (output.contains("Waiting for user info") && output.contains("OK")) {
            log::info!("Authentication successful using cached credentials!");
            self.authenticated = true;
            self.username = Some(username.to_string());
            self.password = Some(password.to_string());
            return Ok(());
        }

        // If cached credentials failed, try with password
        if output.contains("Cached credentials not found") || output.contains("Invalid Password") || !success {
            log::info!("Cached credentials not available, trying with password...");
            log::info!("Steam Guard mobile approval may be required!");

            let (success, output) = self.exec_steamcmd(&[
                &format!("+login {} {}", username, password),
            ]).await?;

            if success || output.contains("Logged in OK") ||
               (output.contains("Waiting for user info") && output.contains("OK")) {
                log::info!("Authentication successful!");
                self.authenticated = true;
                self.username = Some(username.to_string());
                self.password = Some(password.to_string());
                return Ok(());
            }

            if output.contains("Invalid Password") {
                return Err(anyhow!("Invalid password"));
            }

            return Err(anyhow!("Authentication failed: {}", output));
        }

        Err(anyhow!("Authentication failed: {}", output))
    }

    /// Login anonymously
    pub async fn login_anonymous(&mut self) -> Result<()> {
        self.ensure_container_running().await?;

        log::info!("Logging in anonymously...");

        let (success, output) = self.exec_steamcmd(&["+login anonymous"]).await?;

        if success {
            log::info!("Anonymous login successful");
            self.authenticated = true;
            self.anonymous = true;
            Ok(())
        } else {
            Err(anyhow!("Anonymous login failed: {}", output))
        }
    }

    /// Download a workshop item
    ///
    /// Uses cached credentials from the volume for fast downloads.
    pub async fn download_workshop_item(
        &mut self,
        app_id: u32,
        workshop_id: &str,
        username: &str,
        _password: &str,
    ) -> Result<PathBuf> {
        self.ensure_container_running().await?;

        log::info!("Downloading workshop item {} for app {}", workshop_id, app_id);

        // Use cached credentials (login with just username)
        // The password is only needed if cache is empty, which should be handled by auth
        let (success, output) = self.exec_steamcmd(&[
            &format!("+login {}", username),
            &format!("+workshop_download_item {} {} validate", app_id, workshop_id),
        ]).await?;

        let workshop_path = self.config.workshop_host_path
            .join("content")
            .join(app_id.to_string())
            .join(workshop_id);

        // Check for download success
        if success || output.contains("Success. Downloaded item") || workshop_path.exists() {
            self.authenticated = true;
            self.username = Some(username.to_string());
            log::info!("Download complete: {:?}", workshop_path);
            return Ok(workshop_path);
        }

        // Check for specific errors
        if output.contains("No subscription") {
            return Err(anyhow!("No subscription to this workshop item"));
        }

        if output.contains("Cached credentials not found") {
            return Err(anyhow!("Not authenticated. Please login first via Settings."));
        }

        Err(anyhow!("Download failed: {}", output))
    }

    /// Check if authenticated
    pub fn is_authenticated(&self) -> bool {
        self.authenticated
    }

    /// Check if logged in anonymously
    pub fn is_anonymous(&self) -> bool {
        self.anonymous
    }

    /// Get the username if authenticated
    pub fn username(&self) -> Option<&str> {
        self.username.as_deref()
    }

    /// Get the workshop path for a given app/workshop ID
    pub fn workshop_item_path(&self, app_id: u32, workshop_id: &str) -> PathBuf {
        self.config.workshop_host_path
            .join("content")
            .join(app_id.to_string())
            .join(workshop_id)
    }

    /// Close the session (stops the persistent container)
    pub async fn close(&mut self) -> Result<()> {
        log::info!("Stopping persistent container...");
        self.cleanup_container().await;
        self.authenticated = false;
        self.anonymous = false;
        self.container_running = false;
        Ok(())
    }
}

impl Drop for PodmanSession {
    fn drop(&mut self) {
        // Note: Container cleanup happens async, so we can't do it in Drop
        // The container will be cleaned up on next session start or manually
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_podman_available() {
        let result = tokio::process::Command::new("podman")
            .arg("--version")
            .output()
            .await;

        match result {
            Ok(output) => {
                if output.status.success() {
                    let version = String::from_utf8_lossy(&output.stdout);
                    println!("Podman version: {}", version);
                } else {
                    println!("Podman not working properly");
                }
            }
            Err(_) => {
                println!("Podman not installed");
            }
        }
    }

    #[tokio::test]
    async fn test_config_default() {
        let config = PodmanConfig::default();
        assert_eq!(config.image, CONTAINER_IMAGE);
        assert_eq!(config.cache_volume, CACHE_VOLUME);
        assert_eq!(config.container_name, CONTAINER_NAME);
    }
}
