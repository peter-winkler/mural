//! App management functionality for SteamCMD
//!
//! This module provides functionality for:
//! - Installing and updating apps (game servers, tools)
//! - Querying app information and status
//! - Managing depots and beta branches
//! - Backing up installed apps

use anyhow::{anyhow, Context, Result};
use std::path::PathBuf;
use std::time::Duration;

use crate::output::{
    parse_app_update_state, AppInfo, AppStatus, AppUpdateState, DownloadProgress, InstalledApp,
};
use crate::session::Session;

/// Options for app updates
#[derive(Debug, Clone, Default)]
pub struct AppUpdateOptions {
    /// Validate files after download
    pub validate: bool,
    /// Beta branch name (e.g., "experimental", "legacy")
    pub beta: Option<String>,
    /// Beta password if required
    pub beta_password: Option<String>,
    /// Language for the app
    pub language: Option<String>,
}

impl AppUpdateOptions {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn validate(mut self) -> Self {
        self.validate = true;
        self
    }

    pub fn beta(mut self, branch: impl Into<String>) -> Self {
        self.beta = Some(branch.into());
        self
    }

    pub fn beta_with_password(mut self, branch: impl Into<String>, password: impl Into<String>) -> Self {
        self.beta = Some(branch.into());
        self.beta_password = Some(password.into());
        self
    }

    pub fn language(mut self, lang: impl Into<String>) -> Self {
        self.language = Some(lang.into());
        self
    }

    fn to_command_args(&self) -> String {
        let mut args = String::new();

        if self.validate {
            args.push_str(" -validate");
        }
        if let Some(ref beta) = self.beta {
            args.push_str(&format!(" -beta {}", beta));
        }
        if let Some(ref password) = self.beta_password {
            args.push_str(&format!(" -betapassword {}", password));
        }
        if let Some(ref lang) = self.language {
            args.push_str(&format!(" -language {}", lang));
        }

        args
    }
}

/// Options for depot downloads
#[derive(Debug, Clone)]
pub struct DepotDownloadOptions {
    /// Specific manifest ID to download (for historical versions)
    pub manifest_id: Option<String>,
    /// Delta download from a specific manifest
    pub delta_manifest_id: Option<String>,
}

impl Default for DepotDownloadOptions {
    fn default() -> Self {
        Self {
            manifest_id: None,
            delta_manifest_id: None,
        }
    }
}

/// Result of an app update operation
#[derive(Debug, Clone)]
pub struct AppUpdateResult {
    pub app_id: u32,
    pub success: bool,
    pub already_up_to_date: bool,
    pub install_path: Option<PathBuf>,
    pub bytes_downloaded: u64,
}

/// Result of a depot download
#[derive(Debug, Clone)]
pub struct DepotDownloadResult {
    pub app_id: u32,
    pub depot_id: u32,
    pub manifest_id: String,
    pub download_path: PathBuf,
}

/// Progress callback type for downloads
pub type ProgressCallback = Box<dyn Fn(DownloadProgress) + Send + Sync>;

/// App management interface
pub struct Apps;

impl Apps {
    /// Install or update an app
    ///
    /// This is the primary method for installing game servers and other Steam apps.
    ///
    /// # Arguments
    /// * `session` - Active SteamCMD session
    /// * `app_id` - Steam App ID to install/update
    /// * `options` - Optional update options (validation, beta branch, etc.)
    /// * `timeout` - Maximum time to wait for the update
    ///
    /// # Example
    /// ```ignore
    /// use steamcmd_rs::apps::{Apps, AppUpdateOptions};
    /// use std::time::Duration;
    ///
    /// // Install CS2 dedicated server
    /// let result = Apps::update(
    ///     &mut session,
    ///     730,
    ///     Some(AppUpdateOptions::new().validate()),
    ///     Duration::from_secs(3600),
    /// ).await?;
    /// ```
    pub async fn update(
        session: &mut Session,
        app_id: u32,
        options: Option<AppUpdateOptions>,
        timeout: Duration,
    ) -> Result<AppUpdateResult> {
        let opts = options.unwrap_or_default();
        let cmd = format!("app_update {}{}", app_id, opts.to_command_args());

        log::info!("Starting app update: {}", cmd);
        session.send_command(&cmd).await?;

        Self::wait_for_update_complete(session, app_id, timeout).await
    }

    /// Install or update an app with progress callback
    ///
    /// Same as `update` but calls the progress callback during download.
    pub async fn update_with_progress<F>(
        session: &mut Session,
        app_id: u32,
        options: Option<AppUpdateOptions>,
        timeout: Duration,
        progress_callback: F,
    ) -> Result<AppUpdateResult>
    where
        F: Fn(DownloadProgress) + Send + Sync,
    {
        let opts = options.unwrap_or_default();
        let cmd = format!("app_update {}{}", app_id, opts.to_command_args());

        log::info!("Starting app update with progress: {}", cmd);
        session.send_command(&cmd).await?;

        Self::wait_for_update_with_progress(session, app_id, timeout, progress_callback).await
    }

    /// Wait for an update to complete
    async fn wait_for_update_complete(
        session: &mut Session,
        app_id: u32,
        timeout: Duration,
    ) -> Result<AppUpdateResult> {
        let deadline = tokio::time::Instant::now() + timeout;
        let mut bytes_downloaded = 0u64;

        while tokio::time::Instant::now() < deadline {
            match tokio::time::timeout_at(deadline, session.recv_line()).await {
                Ok(Some(line)) => {
                    if let Some(state) = parse_app_update_state(&line) {
                        match state {
                            AppUpdateState::Complete(id) => {
                                let effective_id = if id != 0 { id } else { app_id };
                                return Ok(AppUpdateResult {
                                    app_id: effective_id,
                                    success: true,
                                    already_up_to_date: false,
                                    install_path: None,
                                    bytes_downloaded,
                                });
                            }
                            AppUpdateState::UpToDate(id) => {
                                let effective_id = if id != 0 { id } else { app_id };
                                return Ok(AppUpdateResult {
                                    app_id: effective_id,
                                    success: true,
                                    already_up_to_date: true,
                                    install_path: None,
                                    bytes_downloaded: 0,
                                });
                            }
                            AppUpdateState::Failed(id, msg) => {
                                let effective_id = if id != 0 { id } else { app_id };
                                return Err(anyhow!("App {} update failed: {}", effective_id, msg));
                            }
                            AppUpdateState::Downloading(_, _, downloaded, _) => {
                                bytes_downloaded = downloaded;
                            }
                            _ => {}
                        }
                    }
                }
                Ok(None) => break,
                Err(_) => break,
            }
        }

        Err(anyhow!("App update timeout for app {}", app_id))
    }

    /// Wait for update with progress callback
    async fn wait_for_update_with_progress<F>(
        session: &mut Session,
        app_id: u32,
        timeout: Duration,
        progress_callback: F,
    ) -> Result<AppUpdateResult>
    where
        F: Fn(DownloadProgress) + Send + Sync,
    {
        let deadline = tokio::time::Instant::now() + timeout;
        let mut bytes_downloaded = 0u64;

        while tokio::time::Instant::now() < deadline {
            match tokio::time::timeout_at(deadline, session.recv_line()).await {
                Ok(Some(line)) => {
                    // Check for progress
                    if let Some(progress) = crate::output::parse_download_progress(&line) {
                        progress_callback(progress);
                    }

                    if let Some(state) = parse_app_update_state(&line) {
                        match state {
                            AppUpdateState::Complete(id) => {
                                let effective_id = if id != 0 { id } else { app_id };
                                return Ok(AppUpdateResult {
                                    app_id: effective_id,
                                    success: true,
                                    already_up_to_date: false,
                                    install_path: None,
                                    bytes_downloaded,
                                });
                            }
                            AppUpdateState::UpToDate(id) => {
                                let effective_id = if id != 0 { id } else { app_id };
                                return Ok(AppUpdateResult {
                                    app_id: effective_id,
                                    success: true,
                                    already_up_to_date: true,
                                    install_path: None,
                                    bytes_downloaded: 0,
                                });
                            }
                            AppUpdateState::Failed(id, msg) => {
                                let effective_id = if id != 0 { id } else { app_id };
                                return Err(anyhow!("App {} update failed: {}", effective_id, msg));
                            }
                            AppUpdateState::Downloading(_, _, downloaded, total) => {
                                bytes_downloaded = downloaded;
                                let percent = if total > 0 {
                                    (downloaded as f32 / total as f32) * 100.0
                                } else {
                                    0.0
                                };
                                progress_callback(DownloadProgress {
                                    id: app_id.to_string(),
                                    percent,
                                    bytes_downloaded: downloaded,
                                    bytes_total: total,
                                    download_rate: 0,
                                });
                            }
                            _ => {}
                        }
                    }
                }
                Ok(None) => break,
                Err(_) => break,
            }
        }

        Err(anyhow!("App update timeout for app {}", app_id))
    }

    /// Get app information
    ///
    /// Returns metadata about an app including name, depots, and available branches.
    pub async fn info(session: &mut Session, app_id: u32) -> Result<AppInfo> {
        // First request the app info
        session.send_command(&format!("app_info_request {}", app_id)).await?;
        tokio::time::sleep(Duration::from_millis(500)).await;

        // Then print it
        session.send_command(&format!("app_info_print {}", app_id)).await?;

        // Collect output and parse
        let output = session.read_output(Duration::from_secs(5)).await?;
        Self::parse_app_info(app_id, &output)
    }

    /// Parse app_info_print output
    fn parse_app_info(app_id: u32, lines: &[String]) -> Result<AppInfo> {
        let mut info = AppInfo {
            app_id,
            ..Default::default()
        };

        let mut in_depots = false;
        let mut in_branches = false;

        for line in lines {
            let trimmed = line.trim();

            // Parse name
            if trimmed.starts_with("\"name\"") {
                if let Some(name) = trimmed.split('"').nth(3) {
                    info.name = name.to_string();
                }
            }

            // Parse installdir
            if trimmed.starts_with("\"installdir\"") {
                if let Some(dir) = trimmed.split('"').nth(3) {
                    info.install_dir = dir.to_string();
                }
            }

            // Track sections
            if trimmed == "\"depots\"" {
                in_depots = true;
                in_branches = false;
            } else if trimmed == "\"branches\"" {
                in_branches = true;
                in_depots = false;
            } else if trimmed == "}" {
                // Could be end of section
            }

            // Parse depot IDs (they're keys like "228990")
            if in_depots && !in_branches {
                if let Some(depot_str) = trimmed.strip_prefix('"') {
                    if let Some(depot_str) = depot_str.split('"').next() {
                        if let Ok(depot_id) = depot_str.parse::<u32>() {
                            info.depots.push(depot_id);
                        }
                    }
                }
            }

            // Parse branch names
            if in_branches {
                if let Some(branch_str) = trimmed.strip_prefix('"') {
                    if let Some(branch) = branch_str.split('"').next() {
                        if branch != "branches" && !branch.is_empty() && branch != "public" {
                            // Skip special keys, but include actual branch names
                            if !["buildid", "timeupdated", "pwdrequired", "description"].contains(&branch) {
                                info.branches.push(branch.to_string());
                            }
                        }
                    }
                }
            }
        }

        // Always add "public" as a branch if we found any branches section
        if in_branches || !info.branches.is_empty() {
            info.branches.insert(0, "public".to_string());
        }

        Ok(info)
    }

    /// List installed apps
    pub async fn installed(session: &mut Session) -> Result<Vec<InstalledApp>> {
        session.send_command("apps_installed").await?;

        let output = session.read_output(Duration::from_secs(5)).await?;
        Self::parse_installed_apps(&output)
    }

    /// Parse apps_installed output
    fn parse_installed_apps(lines: &[String]) -> Result<Vec<InstalledApp>> {
        let mut apps = Vec::new();

        for line in lines {
            // Format: "AppID 730 : name "Counter-Strike 2" : buildid ... : path "/path/to/app""
            if line.contains("AppID") && line.contains(":") {
                let parts: Vec<&str> = line.split(':').collect();
                if parts.len() >= 2 {
                    // Extract app ID
                    let app_id = parts[0]
                        .split_whitespace()
                        .find(|s| s.parse::<u32>().is_ok())
                        .and_then(|s| s.parse().ok())
                        .unwrap_or(0);

                    // Extract name
                    let name = parts.get(1)
                        .and_then(|s| s.split('"').nth(1))
                        .unwrap_or("Unknown")
                        .to_string();

                    // Extract path
                    let install_path = parts.iter()
                        .find(|s| s.contains("path"))
                        .and_then(|s| s.split('"').nth(1))
                        .map(PathBuf::from)
                        .unwrap_or_default();

                    if app_id > 0 {
                        apps.push(InstalledApp {
                            app_id,
                            name,
                            install_path,
                            bytes_downloaded: 0,
                            bytes_total: 0,
                        });
                    }
                }
            }
        }

        Ok(apps)
    }

    /// Check app status
    pub async fn status(session: &mut Session, app_id: u32) -> Result<AppStatus> {
        session.send_command(&format!("app_status {}", app_id)).await?;

        let output = session.read_output(Duration::from_secs(5)).await?;

        for line in &output {
            let lower = line.to_lowercase();
            if lower.contains("not installed") {
                return Ok(AppStatus::NotInstalled);
            }
            if lower.contains("update required") || lower.contains("needs update") {
                return Ok(AppStatus::UpdateRequired);
            }
            if lower.contains("updating") || lower.contains("downloading") {
                return Ok(AppStatus::Updating);
            }
            if lower.contains("fully installed") || lower.contains("up to date") {
                return Ok(AppStatus::Installed);
            }
        }

        // If no status found, try to infer from other output
        Ok(AppStatus::NotInstalled)
    }

    /// Download a specific depot
    ///
    /// This allows downloading specific depots, useful for:
    /// - Downloading older versions via manifest ID
    /// - Getting specific platform depots
    /// - Modding and content extraction
    ///
    /// # Arguments
    /// * `session` - Active SteamCMD session
    /// * `app_id` - App ID the depot belongs to
    /// * `depot_id` - Depot ID to download
    /// * `options` - Optional download options (manifest ID, etc.)
    /// * `timeout` - Maximum time to wait
    pub async fn download_depot(
        session: &mut Session,
        app_id: u32,
        depot_id: u32,
        options: Option<DepotDownloadOptions>,
        timeout: Duration,
    ) -> Result<DepotDownloadResult> {
        let opts = options.unwrap_or_default();

        let cmd = if let Some(ref manifest) = opts.manifest_id {
            format!("download_depot {} {} {}", app_id, depot_id, manifest)
        } else {
            format!("download_depot {} {}", app_id, depot_id)
        };

        log::info!("Starting depot download: {}", cmd);
        session.send_command(&cmd).await?;

        // Wait for completion
        let deadline = tokio::time::Instant::now() + timeout;
        let mut download_path = PathBuf::new();
        let mut manifest_id = String::new();

        while tokio::time::Instant::now() < deadline {
            match tokio::time::timeout_at(deadline, session.recv_line()).await {
                Ok(Some(line)) => {
                    // Look for success message
                    // "Depot download complete" or similar
                    if line.contains("download complete") || line.contains("Downloaded depot") {
                        // Try to extract path
                        if let Some(path_start) = line.find('"') {
                            if let Some(path_end) = line[path_start + 1..].find('"') {
                                download_path = PathBuf::from(&line[path_start + 1..path_start + 1 + path_end]);
                            }
                        }

                        return Ok(DepotDownloadResult {
                            app_id,
                            depot_id,
                            manifest_id: manifest_id.clone(),
                            download_path,
                        });
                    }

                    // Extract manifest ID if mentioned
                    if line.contains("manifest") {
                        if let Some(mid) = line.split_whitespace()
                            .find(|s| s.chars().all(|c| c.is_numeric()) && s.len() > 10)
                        {
                            manifest_id = mid.to_string();
                        }
                    }

                    // Check for errors
                    if line.contains("ERROR") || line.contains("Failed") {
                        return Err(anyhow!("Depot download failed: {}", line));
                    }
                }
                Ok(None) => break,
                Err(_) => break,
            }
        }

        Err(anyhow!("Depot download timeout for depot {}", depot_id))
    }

    /// Create a backup of an installed app
    ///
    /// # Arguments
    /// * `session` - Active SteamCMD session
    /// * `app_id` - App ID to backup
    /// * `backup_path` - Directory to store the backup
    /// * `max_size_mb` - Optional maximum size per backup file in MB
    pub async fn backup(
        session: &mut Session,
        app_id: u32,
        backup_path: impl AsRef<std::path::Path>,
        max_size_mb: Option<u32>,
    ) -> Result<PathBuf> {
        let path = backup_path.as_ref();

        // Ensure backup directory exists
        if !path.exists() {
            std::fs::create_dir_all(path)
                .context("Failed to create backup directory")?;
        }

        let cmd = if let Some(size) = max_size_mb {
            format!("app_backup {} \"{}\" {}", app_id, path.display(), size)
        } else {
            format!("app_backup {} \"{}\"", app_id, path.display())
        };

        log::info!("Starting app backup: {}", cmd);
        session.send_command(&cmd).await?;

        // Wait for backup completion (can take a long time)
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3600); // 1 hour max

        while tokio::time::Instant::now() < deadline {
            match tokio::time::timeout_at(deadline, session.recv_line()).await {
                Ok(Some(line)) => {
                    if line.contains("backup complete") || line.contains("Backup finished") {
                        return Ok(path.to_path_buf());
                    }
                    if line.contains("ERROR") || line.contains("Failed") {
                        return Err(anyhow!("Backup failed: {}", line));
                    }
                }
                Ok(None) => break,
                Err(_) => break,
            }
        }

        Err(anyhow!("Backup timeout for app {}", app_id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_app_update_options() {
        let opts = AppUpdateOptions::new()
            .validate()
            .beta("experimental")
            .language("english");

        let args = opts.to_command_args();
        assert!(args.contains("-validate"));
        assert!(args.contains("-beta experimental"));
        assert!(args.contains("-language english"));
    }

    #[test]
    fn test_app_update_options_with_password() {
        let opts = AppUpdateOptions::new()
            .beta_with_password("private", "secret123");

        let args = opts.to_command_args();
        assert!(args.contains("-beta private"));
        assert!(args.contains("-betapassword secret123"));
    }
}
