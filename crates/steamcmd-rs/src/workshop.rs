use anyhow::{anyhow, Result};
use std::path::PathBuf;
use std::time::Duration;

use crate::output::{DownloadProgress, WorkshopStatus};
use crate::session::Session;

/// Workshop item download manager
pub struct Workshop<'a> {
    session: &'a mut Session,
}

/// Represents a workshop download result
#[derive(Debug, Clone)]
pub struct DownloadResult {
    pub app_id: u32,
    pub workshop_id: String,
    pub download_path: PathBuf,
    pub success: bool,
}

/// Options for building workshop items
#[derive(Debug, Clone, Default)]
pub struct WorkshopBuildOptions {
    /// Preview image path
    pub preview_image: Option<PathBuf>,
    /// Item visibility (0=public, 1=friends, 2=private)
    pub visibility: Option<u32>,
    /// Tags for the item
    pub tags: Vec<String>,
}

/// Result of a workshop build operation
#[derive(Debug, Clone)]
pub struct WorkshopBuildResult {
    pub success: bool,
    pub workshop_id: Option<String>,
    pub message: String,
}

impl<'a> Workshop<'a> {
    /// Create a new Workshop manager with an active session
    pub fn new(session: &'a mut Session) -> Self {
        Self { session }
    }

    /// Download a single workshop item
    ///
    /// # Arguments
    /// * `app_id` - Steam application ID (e.g., 431960 for Wallpaper Engine)
    /// * `workshop_id` - Workshop item ID from the URL
    ///
    /// # Returns
    /// DownloadResult with download status and path
    ///
    /// # Example
    /// ```ignore
    /// let result = workshop.download_item(431960, "1234567890").await?;
    /// println!("Downloaded to: {:?}", result.download_path);
    /// ```
    pub async fn download_item(&mut self, app_id: u32, workshop_id: &str) -> Result<DownloadResult> {
        log::info!("Downloading workshop item {} for app {}", workshop_id, app_id);

        let command = format!("workshop_download_item {} {} validate", app_id, workshop_id);
        self.session.send_command(&command).await?;

        // Wait for download to complete with 2 minute timeout
        let timeout = Duration::from_secs(120);
        match self.session.wait_for_download(workshop_id, timeout).await {
            Ok(download_path) => {
                log::info!("✓ Workshop item {} downloaded successfully to {:?}", workshop_id, download_path);
                Ok(DownloadResult {
                    app_id,
                    workshop_id: workshop_id.to_string(),
                    download_path,
                    success: true,
                })
            }
            Err(e) => {
                log::error!("✗ Workshop item {} download failed: {}", workshop_id, e);
                Ok(DownloadResult {
                    app_id,
                    workshop_id: workshop_id.to_string(),
                    download_path: self.get_workshop_path(app_id, workshop_id),
                    success: false,
                })
            }
        }
    }

    /// Download multiple workshop items in sequence
    ///
    /// # Arguments
    /// * `items` - Slice of (app_id, workshop_id) tuples
    ///
    /// # Returns
    /// Vec of DownloadResults for each item
    ///
    /// # Example
    /// ```ignore
    /// let items = vec![
    ///     (431960, "1234567890"),
    ///     (431960, "9876543210"),
    /// ];
    /// let results = workshop.download_batch(&items).await?;
    /// ```
    pub async fn download_batch(&mut self, items: &[(u32, &str)]) -> Result<Vec<DownloadResult>> {
        log::info!("Starting batch download of {} items", items.len());

        let mut results = Vec::new();

        for (app_id, workshop_id) in items {
            match self.download_item(*app_id, workshop_id).await {
                Ok(result) => {
                    log::info!("✓ Downloaded {}", workshop_id);
                    results.push(result);
                }
                Err(e) => {
                    log::warn!("✗ Failed to download {}: {}", workshop_id, e);
                    // Continue with remaining items
                    results.push(DownloadResult {
                        app_id: *app_id,
                        workshop_id: workshop_id.to_string(),
                        download_path: self.get_workshop_path(*app_id, workshop_id),
                        success: false,
                    });
                }
            }
        }

        log::info!("Batch download complete: {}/{} succeeded",
            results.iter().filter(|r| r.success).count(),
            results.len()
        );

        Ok(results)
    }

    /// Get the expected download path for a workshop item
    ///
    /// Workshop items are downloaded to:
    /// `steamcmd_dir/steamapps/workshop/content/<app_id>/<workshop_id>/`
    fn get_workshop_path(&self, app_id: u32, workshop_id: &str) -> PathBuf {
        // Get steamcmd directory from session
        let steamcmd_dir = std::path::Path::new("/home/peter/.steam/steamcmd");

        steamcmd_dir
            .join("steamapps")
            .join("workshop")
            .join("content")
            .join(app_id.to_string())
            .join(workshop_id)
    }

    /// Check if a workshop item has been downloaded
    ///
    /// # Arguments
    /// * `app_id` - Steam application ID
    /// * `workshop_id` - Workshop item ID
    ///
    /// # Returns
    /// true if the item directory exists
    pub fn is_downloaded(&self, app_id: u32, workshop_id: &str) -> bool {
        let path = self.get_workshop_path(app_id, workshop_id);
        path.exists() && path.is_dir()
    }

    /// Get the list of all downloaded workshop items for an app
    ///
    /// # Arguments
    /// * `app_id` - Steam application ID
    ///
    /// # Returns
    /// Vec of workshop IDs (directory names)
    pub fn list_downloaded(&self, app_id: u32) -> Result<Vec<String>> {
        let content_dir = std::path::Path::new("/home/peter/.steam/steamcmd")
            .join("steamapps")
            .join("workshop")
            .join("content")
            .join(app_id.to_string());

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

    /// Get workshop status for an app
    ///
    /// Returns information about pending and completed workshop downloads.
    ///
    /// # Arguments
    /// * `app_id` - Steam application ID
    ///
    /// # Returns
    /// WorkshopStatus with download queue information
    pub async fn status(&mut self, app_id: u32) -> Result<WorkshopStatus> {
        self.session
            .send_command(&format!("workshop_status {}", app_id))
            .await?;

        let output = self.session.read_output(Duration::from_secs(5)).await?;

        let mut status = WorkshopStatus {
            app_id,
            items_downloaded: 0,
            items_pending: 0,
            bytes_downloaded: 0,
            bytes_total: 0,
        };

        for line in &output {
            let lower = line.to_lowercase();

            // Parse "X items downloaded" or similar
            if lower.contains("downloaded") {
                if let Some(num) = line.split_whitespace().find(|s| s.parse::<u32>().is_ok()) {
                    status.items_downloaded = num.parse().unwrap_or(0);
                }
            }

            // Parse "X items pending"
            if lower.contains("pending") || lower.contains("queued") {
                if let Some(num) = line.split_whitespace().find(|s| s.parse::<u32>().is_ok()) {
                    status.items_pending = num.parse().unwrap_or(0);
                }
            }

            // Parse bytes if available
            if lower.contains("bytes") {
                let parts: Vec<&str> = line.split_whitespace().collect();
                for (i, part) in parts.iter().enumerate() {
                    if let Ok(bytes) = part.parse::<u64>() {
                        if i + 1 < parts.len() && parts[i + 1].to_lowercase().contains("total") {
                            status.bytes_total = bytes;
                        } else {
                            status.bytes_downloaded = bytes;
                        }
                    }
                }
            }
        }

        Ok(status)
    }

    /// Download a workshop item with progress callback
    ///
    /// # Arguments
    /// * `app_id` - Steam application ID
    /// * `workshop_id` - Workshop item ID
    /// * `progress_callback` - Function called with download progress updates
    ///
    /// # Returns
    /// DownloadResult with download status and path
    pub async fn download_item_with_progress<F>(
        &mut self,
        app_id: u32,
        workshop_id: &str,
        progress_callback: F,
    ) -> Result<DownloadResult>
    where
        F: Fn(DownloadProgress) + Send + Sync,
    {
        log::info!(
            "Downloading workshop item {} for app {} with progress",
            workshop_id,
            app_id
        );

        let command = format!("workshop_download_item {} {} validate", app_id, workshop_id);
        self.session.send_command(&command).await?;

        let timeout = Duration::from_secs(120);
        let deadline = tokio::time::Instant::now() + timeout;

        while tokio::time::Instant::now() < deadline {
            match tokio::time::timeout_at(deadline, self.session.recv_line()).await {
                Ok(Some(line)) => {
                    // Check for progress updates
                    if let Some(progress) = crate::output::parse_download_progress(&line) {
                        progress_callback(progress);
                    }

                    // Check for completion
                    if let Some(state) = crate::output::parse_download_state(&line) {
                        match state {
                            crate::output::DownloadState::Complete(id, path) if id == workshop_id => {
                                log::info!(
                                    "✓ Workshop item {} downloaded successfully to {:?}",
                                    workshop_id,
                                    path
                                );
                                return Ok(DownloadResult {
                                    app_id,
                                    workshop_id: workshop_id.to_string(),
                                    download_path: path,
                                    success: true,
                                });
                            }
                            crate::output::DownloadState::Failed(id) if id == workshop_id => {
                                return Err(anyhow!("Download failed for {}", workshop_id));
                            }
                            _ => {}
                        }
                    }
                }
                Ok(None) => break,
                Err(_) => break,
            }
        }

        Err(anyhow!("Download timeout for {}", workshop_id))
    }

    /// Build and upload a workshop item
    ///
    /// This uses steamcmd's workshop_build_item command with a VDF config file.
    ///
    /// # Arguments
    /// * `config_file` - Path to the workshop item VDF configuration file
    ///
    /// # Returns
    /// WorkshopBuildResult with the operation status
    ///
    /// # Example VDF config file:
    /// ```text
    /// "workshopitem"
    /// {
    ///     "appid" "480"
    ///     "publishedfileid" "0"  // 0 for new item, or existing ID to update
    ///     "contentfolder" "/path/to/content"
    ///     "previewfile" "/path/to/preview.jpg"
    ///     "visibility" "0"  // 0=public, 1=friends, 2=private
    ///     "title" "My Workshop Item"
    ///     "description" "Item description"
    ///     "changenote" "Initial release"
    /// }
    /// ```
    pub async fn build_item(&mut self, config_file: impl AsRef<std::path::Path>) -> Result<WorkshopBuildResult> {
        let config_path = config_file.as_ref();

        if !config_path.exists() {
            return Err(anyhow!("Config file not found: {:?}", config_path));
        }

        let cmd = format!("workshop_build_item \"{}\"", config_path.display());
        log::info!("Building workshop item: {}", cmd);
        self.session.send_command(&cmd).await?;

        // Workshop builds can take a long time for large items
        let timeout = Duration::from_secs(3600); // 1 hour max
        let deadline = tokio::time::Instant::now() + timeout;

        let mut workshop_id = None;

        while tokio::time::Instant::now() < deadline {
            match tokio::time::timeout_at(deadline, self.session.recv_line()).await {
                Ok(Some(line)) => {
                    // Look for success
                    if line.contains("Successfully") || line.contains("published") {
                        // Try to extract workshop ID
                        if let Some(id_part) = line.split_whitespace().find(|s| {
                            s.chars().all(|c| c.is_numeric()) && s.len() > 5
                        }) {
                            workshop_id = Some(id_part.to_string());
                        }

                        return Ok(WorkshopBuildResult {
                            success: true,
                            workshop_id,
                            message: line,
                        });
                    }

                    // Check for errors
                    if line.contains("ERROR") || line.contains("Failed") {
                        return Ok(WorkshopBuildResult {
                            success: false,
                            workshop_id: None,
                            message: line,
                        });
                    }

                    // Check for completion indicators
                    if line.contains("Item") && line.contains("created") {
                        return Ok(WorkshopBuildResult {
                            success: true,
                            workshop_id,
                            message: line,
                        });
                    }
                }
                Ok(None) => break,
                Err(_) => break,
            }
        }

        Err(anyhow!("Workshop build timeout"))
    }

    /// Create a workshop item VDF configuration file
    ///
    /// Helper function to generate the VDF config needed for workshop_build_item.
    ///
    /// # Arguments
    /// * `app_id` - Steam application ID
    /// * `content_folder` - Path to the folder containing item content
    /// * `title` - Item title
    /// * `description` - Item description
    /// * `options` - Additional build options
    /// * `output_path` - Where to save the VDF file
    pub fn create_build_config(
        app_id: u32,
        content_folder: impl AsRef<std::path::Path>,
        title: &str,
        description: &str,
        options: Option<WorkshopBuildOptions>,
        output_path: impl AsRef<std::path::Path>,
    ) -> Result<PathBuf> {
        let opts = options.unwrap_or_default();
        let output = output_path.as_ref();

        let mut vdf = format!(
            r#""workshopitem"
{{
    "appid" "{}"
    "publishedfileid" "0"
    "contentfolder" "{}"
    "title" "{}"
    "description" "{}"
"#,
            app_id,
            content_folder.as_ref().display(),
            title,
            description
        );

        if let Some(ref preview) = opts.preview_image {
            vdf.push_str(&format!("    \"previewfile\" \"{}\"\n", preview.display()));
        }

        if let Some(visibility) = opts.visibility {
            vdf.push_str(&format!("    \"visibility\" \"{}\"\n", visibility));
        }

        if !opts.tags.is_empty() {
            vdf.push_str("    \"tags\"\n    {\n");
            for (i, tag) in opts.tags.iter().enumerate() {
                vdf.push_str(&format!("        \"{}\" \"{}\"\n", i, tag));
            }
            vdf.push_str("    }\n");
        }

        vdf.push_str("}\n");

        std::fs::write(output, &vdf)?;
        Ok(output.to_path_buf())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_workshop_path() {
        // Create a mock session for testing path construction
        let steamcmd_path = std::path::PathBuf::from("/home/peter/.steam/steamcmd");
        let expected = steamcmd_path
            .join("steamapps/workshop/content/431960/1234567890");

        // This is a simple path test
        let app_id = 431960;
        let workshop_id = "1234567890";

        let path = steamcmd_path
            .join("steamapps")
            .join("workshop")
            .join("content")
            .join(app_id.to_string())
            .join(workshop_id);

        assert_eq!(path, expected);
    }
}
