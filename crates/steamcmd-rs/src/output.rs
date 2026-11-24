/// Represents different authentication states detected from SteamCMD output
#[derive(Debug, Clone, PartialEq)]
pub enum AuthState {
    /// Login attempt detected
    LoginAttempt,
    /// Using cached credentials
    UsingCachedCredentials,
    /// Login successful
    LoginSuccess,
    /// Invalid password error
    InvalidPassword,
    /// Waiting for Steam Guard approval
    WaitingForGuard,
    /// Two-factor code required
    TwoFactorRequired,
    /// Unknown/unhandled state
    Unknown,
}

/// Represents download progress states
#[derive(Debug, Clone, PartialEq)]
pub enum DownloadState {
    /// Download started for workshop ID
    Downloading(String),
    /// Download complete with path
    Complete(String, std::path::PathBuf),
    /// Download failed
    Failed(String),
}

/// Represents app update states
#[derive(Debug, Clone, PartialEq)]
pub enum AppUpdateState {
    /// Update started
    Starting(u32),
    /// Validating files
    Validating(u32),
    /// Downloading (app_id, percent, bytes_downloaded, bytes_total)
    Downloading(u32, f32, u64, u64),
    /// Preallocating disk space
    Preallocating(u32),
    /// Verifying installation
    Verifying(u32),
    /// Update complete
    Complete(u32),
    /// Update failed with error
    Failed(u32, String),
    /// App already up to date
    UpToDate(u32),
}

/// Represents app info from app_info_print
#[derive(Debug, Clone, Default)]
pub struct AppInfo {
    pub app_id: u32,
    pub name: String,
    pub install_dir: String,
    pub depots: Vec<u32>,
    pub branches: Vec<String>,
}

/// Represents an installed app
#[derive(Debug, Clone)]
pub struct InstalledApp {
    pub app_id: u32,
    pub name: String,
    pub install_path: std::path::PathBuf,
    pub bytes_downloaded: u64,
    pub bytes_total: u64,
}

/// Represents app status
#[derive(Debug, Clone, PartialEq)]
pub enum AppStatus {
    /// App is not installed
    NotInstalled,
    /// App is installed and up to date
    Installed,
    /// App needs update
    UpdateRequired,
    /// App is currently updating
    Updating,
}

/// Represents workshop status
#[derive(Debug, Clone)]
pub struct WorkshopStatus {
    pub app_id: u32,
    pub items_downloaded: u32,
    pub items_pending: u32,
    pub bytes_downloaded: u64,
    pub bytes_total: u64,
}

/// Represents download progress for callbacks
#[derive(Debug, Clone)]
pub struct DownloadProgress {
    pub id: String,
    pub percent: f32,
    pub bytes_downloaded: u64,
    pub bytes_total: u64,
    pub download_rate: u64, // bytes per second
}

/// Strip ANSI escape codes from a string
fn strip_ansi_codes(s: &str) -> String {
    // Remove ANSI escape sequences like \x1b[0m, \x1b[1m, [0m, etc.
    let re = regex::Regex::new(r"\x1b\[[0-9;]*m|\[[0-9;]*m").unwrap();
    re.replace_all(s, "").to_string()
}

/// Parse SteamCMD output line to detect authentication state
pub fn parse_auth_state(line: &str) -> Option<AuthState> {
    // Strip ANSI codes first for reliable parsing
    let clean_line = strip_ansi_codes(line);

    // Check more specific patterns first
    if clean_line.contains("Logging in user") && clean_line.ends_with("OK") {
        // Successful login: "Logging in user 'X' [U:1:Y] to Steam Public...OK"
        Some(AuthState::LoginSuccess)
    } else if clean_line.contains("Logged in OK") || clean_line.contains("Waiting for user info") {
        Some(AuthState::LoginSuccess)
    } else if clean_line.contains("Logging in using cached credentials") {
        Some(AuthState::UsingCachedCredentials)
    } else if clean_line.contains("Logging in user") || clean_line.contains("Logging in using") {
        Some(AuthState::LoginAttempt)
    } else if clean_line.contains("ERROR") && clean_line.contains("Invalid Password") {
        Some(AuthState::InvalidPassword)
    } else if clean_line.contains("Steam Guard") || clean_line.contains("Please confirm") {
        Some(AuthState::WaitingForGuard)
    } else if clean_line.contains("Two-factor code") || clean_line.contains("GUARD:") {
        Some(AuthState::TwoFactorRequired)
    } else {
        None
    }
}

/// Parse download progress from SteamCMD output
pub fn parse_download_state(line: &str) -> Option<DownloadState> {
    // Parse "Downloading item X ..."
    if line.contains("Downloading item") {
        let id = line
            .split("Downloading item ")
            .nth(1)?
            .split(' ')
            .next()?
            .to_string();
        return Some(DownloadState::Downloading(id));
    }

    // Parse "Success. Downloaded item X to PATH (BYTES bytes)"
    if line.contains("Success. Downloaded item") {
        let parts: Vec<&str> = line.split("Downloaded item ").collect();
        if parts.len() >= 2 {
            let remaining = parts[1];
            let id_parts: Vec<&str> = remaining.split(" to \"").collect();
            if id_parts.len() >= 2 {
                let id = id_parts[0].trim().to_string();
                let path_str = id_parts[1].split('\"').next()?;
                let path = std::path::PathBuf::from(path_str);
                return Some(DownloadState::Complete(id, path));
            }
        }
    }

    // Parse failure
    if line.contains("ERROR") && line.contains("Failed to download") {
        let id = line
            .split("item ")
            .nth(1)?
            .split(' ')
            .next()?
            .to_string();
        return Some(DownloadState::Failed(id));
    }

    None
}

/// Parse app update state from SteamCMD output
pub fn parse_app_update_state(line: &str) -> Option<AppUpdateState> {
    let clean_line = strip_ansi_codes(line);

    // "Update state (0x61) downloading, progress: 45.23 (1234567890 / 2734567890)"
    if clean_line.contains("Update state") && clean_line.contains("downloading") {
        if let Some(progress_part) = clean_line.split("progress: ").nth(1) {
            let parts: Vec<&str> = progress_part.split_whitespace().collect();
            if !parts.is_empty() {
                let percent: f32 = parts[0].parse().unwrap_or(0.0);
                // Parse bytes if available (format: "45.23 (1234 / 5678)")
                let (downloaded, total) = if parts.len() >= 4 {
                    let d = parts[1].trim_start_matches('(').parse().unwrap_or(0);
                    let t = parts[3].trim_end_matches(')').parse().unwrap_or(0);
                    (d, t)
                } else {
                    (0, 0)
                };
                // Try to extract app_id from context
                return Some(AppUpdateState::Downloading(0, percent, downloaded, total));
            }
        }
    }

    // "Update state (0x5) verifying install"
    if clean_line.contains("Update state") && clean_line.contains("verifying") {
        return Some(AppUpdateState::Verifying(0));
    }

    // "Update state (0x1) preallocating"
    if clean_line.contains("Update state") && clean_line.contains("preallocating") {
        return Some(AppUpdateState::Preallocating(0));
    }

    // "Update state (0x101) fully installed"
    if clean_line.contains("fully installed") {
        return Some(AppUpdateState::Complete(0));
    }

    // "Success! App 'X' already up to date."
    if clean_line.contains("already up to date") {
        if let Some(app_str) = clean_line.split("App '").nth(1) {
            if let Some(id_str) = app_str.split('\'').next() {
                if let Ok(app_id) = id_str.parse() {
                    return Some(AppUpdateState::UpToDate(app_id));
                }
            }
        }
        return Some(AppUpdateState::UpToDate(0));
    }

    // "Success! App 'X' fully installed."
    if clean_line.contains("Success!") && clean_line.contains("fully installed") {
        if let Some(app_str) = clean_line.split("App '").nth(1) {
            if let Some(id_str) = app_str.split('\'').next() {
                if let Ok(app_id) = id_str.parse() {
                    return Some(AppUpdateState::Complete(app_id));
                }
            }
        }
        return Some(AppUpdateState::Complete(0));
    }

    // "ERROR! App 'X' ..."
    if clean_line.contains("ERROR!") && clean_line.contains("App") {
        let error_msg = clean_line.clone();
        if let Some(app_str) = clean_line.split("App '").nth(1) {
            if let Some(id_str) = app_str.split('\'').next() {
                if let Ok(app_id) = id_str.parse() {
                    return Some(AppUpdateState::Failed(app_id, error_msg));
                }
            }
        }
        return Some(AppUpdateState::Failed(0, error_msg));
    }

    None
}

/// Parse download progress with percentage from SteamCMD output
pub fn parse_download_progress(line: &str) -> Option<DownloadProgress> {
    let clean_line = strip_ansi_codes(line);

    // Workshop download progress: "Downloading item 123456 ... (50.0%)"
    if clean_line.contains("Downloading item") {
        let id = clean_line
            .split("Downloading item ")
            .nth(1)?
            .split_whitespace()
            .next()?
            .to_string();

        // Try to extract percentage
        let percent = if let Some(pct_part) = clean_line.split('(').nth(1) {
            pct_part.trim_end_matches(')').trim_end_matches('%')
                .parse().unwrap_or(0.0)
        } else {
            0.0
        };

        return Some(DownloadProgress {
            id,
            percent,
            bytes_downloaded: 0,
            bytes_total: 0,
            download_rate: 0,
        });
    }

    // App update progress with bytes
    if clean_line.contains("Update state") && clean_line.contains("progress:") {
        if let Some(progress_part) = clean_line.split("progress: ").nth(1) {
            let parts: Vec<&str> = progress_part.split_whitespace().collect();
            if !parts.is_empty() {
                let percent: f32 = parts[0].parse().unwrap_or(0.0);
                let (downloaded, total) = if parts.len() >= 4 {
                    let d = parts[1].trim_start_matches('(').parse().unwrap_or(0);
                    let t = parts[3].trim_end_matches(')').parse().unwrap_or(0);
                    (d, t)
                } else {
                    (0, 0)
                };

                return Some(DownloadProgress {
                    id: "app_update".to_string(),
                    percent,
                    bytes_downloaded: downloaded,
                    bytes_total: total,
                    download_rate: 0,
                });
            }
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_auth_state() {
        assert_eq!(
            parse_auth_state("Logging in user 'dills__' to Steam Public..."),
            Some(AuthState::LoginAttempt)
        );

        assert_eq!(
            parse_auth_state("Logging in using cached credentials..."),
            Some(AuthState::UsingCachedCredentials)
        );

        // Test the actual Steam success format
        assert_eq!(
            parse_auth_state("Logging in user 'dills__' [U:1:1273400950] to Steam Public...OK"),
            Some(AuthState::LoginSuccess)
        );

        // Also test the legacy format
        assert_eq!(
            parse_auth_state("Logged in OK"),
            Some(AuthState::LoginSuccess)
        );

        assert_eq!(
            parse_auth_state("ERROR: Invalid Password"),
            Some(AuthState::InvalidPassword)
        );

        assert_eq!(parse_auth_state("Some random output"), None);
    }

    #[test]
    fn test_parse_download_state() {
        assert_eq!(
            parse_download_state("Downloading item 123456 ..."),
            Some(DownloadState::Downloading("123456".to_string()))
        );

        let complete_line = "Success. Downloaded item 123456 to \"/path/to/item\" (1024 bytes)";
        match parse_download_state(complete_line) {
            Some(DownloadState::Complete(id, path)) => {
                assert_eq!(id, "123456");
                assert_eq!(path.to_str().unwrap(), "/path/to/item");
            }
            _ => panic!("Expected Complete state"),
        }
    }
}
