//! Script execution functionality for SteamCMD
//!
//! This module provides functionality for:
//! - Executing script files with multiple commands
//! - Creating and managing script files programmatically

use anyhow::{anyhow, Context, Result};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::session::Session;

/// Result of a script execution
#[derive(Debug, Clone)]
pub struct ScriptResult {
    pub success: bool,
    pub commands_executed: usize,
    pub output: Vec<String>,
    pub errors: Vec<String>,
}

/// Script builder for creating SteamCMD scripts programmatically
#[derive(Debug, Clone, Default)]
pub struct ScriptBuilder {
    commands: Vec<String>,
}

impl ScriptBuilder {
    /// Create a new script builder
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a login command
    pub fn login(mut self, username: &str, password: Option<&str>) -> Self {
        let cmd = if let Some(pass) = password {
            format!("login {} {}", username, pass)
        } else {
            format!("login {}", username)
        };
        self.commands.push(cmd);
        self
    }

    /// Add anonymous login
    pub fn login_anonymous(mut self) -> Self {
        self.commands.push("login anonymous".to_string());
        self
    }

    /// Set force install directory
    pub fn force_install_dir(mut self, path: impl AsRef<Path>) -> Self {
        self.commands.push(format!("force_install_dir \"{}\"", path.as_ref().display()));
        self
    }

    /// Add app update command
    pub fn app_update(mut self, app_id: u32, validate: bool) -> Self {
        let cmd = if validate {
            format!("app_update {} validate", app_id)
        } else {
            format!("app_update {}", app_id)
        };
        self.commands.push(cmd);
        self
    }

    /// Add app update with beta branch
    pub fn app_update_beta(mut self, app_id: u32, beta: &str, password: Option<&str>) -> Self {
        let mut cmd = format!("app_update {} -beta {}", app_id, beta);
        if let Some(pass) = password {
            cmd.push_str(&format!(" -betapassword {}", pass));
        }
        self.commands.push(cmd);
        self
    }

    /// Add workshop download command
    pub fn workshop_download(mut self, app_id: u32, workshop_id: &str) -> Self {
        self.commands.push(format!(
            "workshop_download_item {} {} validate",
            app_id, workshop_id
        ));
        self
    }

    /// Add multiple workshop downloads
    pub fn workshop_download_batch(mut self, app_id: u32, workshop_ids: &[&str]) -> Self {
        for id in workshop_ids {
            self.commands.push(format!(
                "workshop_download_item {} {} validate",
                app_id, id
            ));
        }
        self
    }

    /// Add quit command
    pub fn quit(mut self) -> Self {
        self.commands.push("quit".to_string());
        self
    }

    /// Add a custom command
    pub fn command(mut self, cmd: impl Into<String>) -> Self {
        self.commands.push(cmd.into());
        self
    }

    /// Add multiple custom commands
    pub fn commands(mut self, cmds: impl IntoIterator<Item = impl Into<String>>) -> Self {
        for cmd in cmds {
            self.commands.push(cmd.into());
        }
        self
    }

    /// Build the script content as a string
    pub fn build(&self) -> String {
        self.commands.join("\n")
    }

    /// Save the script to a file
    pub fn save(&self, path: impl AsRef<Path>) -> Result<PathBuf> {
        let path = path.as_ref();
        let content = self.build();
        std::fs::write(path, content).context("Failed to write script file")?;
        Ok(path.to_path_buf())
    }

    /// Get the number of commands in the script
    pub fn len(&self) -> usize {
        self.commands.len()
    }

    /// Check if the script is empty
    pub fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }
}

/// Script executor
pub struct Scripts;

impl Scripts {
    /// Execute a script file
    ///
    /// # Arguments
    /// * `session` - Active SteamCMD session
    /// * `script_path` - Path to the script file
    /// * `timeout` - Maximum time to wait for script completion
    ///
    /// # Returns
    /// ScriptResult with execution details
    ///
    /// # Example
    /// ```ignore
    /// use steamcmd_rs::script::Scripts;
    /// use std::time::Duration;
    ///
    /// let result = Scripts::run_file(&mut session, "/path/to/script.txt", Duration::from_secs(300)).await?;
    /// println!("Executed {} commands", result.commands_executed);
    /// ```
    pub async fn run_file(
        session: &mut Session,
        script_path: impl AsRef<Path>,
        timeout: Duration,
    ) -> Result<ScriptResult> {
        let path = script_path.as_ref();

        if !path.exists() {
            return Err(anyhow!("Script file not found: {:?}", path));
        }

        // Count commands for tracking
        let content = std::fs::read_to_string(path)?;
        let command_count = content.lines().filter(|l| !l.trim().is_empty() && !l.starts_with("//")).count();

        let cmd = format!("runscript \"{}\"", path.display());
        log::info!("Executing script: {}", cmd);
        session.send_command(&cmd).await?;

        Self::wait_for_script_completion(session, command_count, timeout).await
    }

    /// Execute a script from a builder
    ///
    /// Creates a temporary file and executes the script.
    pub async fn run_builder(
        session: &mut Session,
        builder: &ScriptBuilder,
        timeout: Duration,
    ) -> Result<ScriptResult> {
        // Create a temporary script file
        let temp_dir = std::env::temp_dir();
        let script_path = temp_dir.join(format!("steamcmd_script_{}.txt", std::process::id()));

        builder.save(&script_path)?;

        let result = Self::run_file(session, &script_path, timeout).await;

        // Clean up temp file
        let _ = std::fs::remove_file(&script_path);

        result
    }

    /// Execute a script from a string
    pub async fn run_string(
        session: &mut Session,
        script_content: &str,
        timeout: Duration,
    ) -> Result<ScriptResult> {
        let temp_dir = std::env::temp_dir();
        let script_path = temp_dir.join(format!("steamcmd_script_{}.txt", std::process::id()));

        std::fs::write(&script_path, script_content)?;

        let result = Self::run_file(session, &script_path, timeout).await;

        // Clean up temp file
        let _ = std::fs::remove_file(&script_path);

        result
    }

    /// Wait for script completion
    async fn wait_for_script_completion(
        session: &mut Session,
        expected_commands: usize,
        timeout: Duration,
    ) -> Result<ScriptResult> {
        let deadline = tokio::time::Instant::now() + timeout;
        let mut output = Vec::new();
        let mut errors = Vec::new();
        let mut completed = false;

        while tokio::time::Instant::now() < deadline {
            match tokio::time::timeout_at(deadline, session.recv_line()).await {
                Ok(Some(line)) => {
                    // Track errors
                    if line.contains("ERROR") || line.contains("Failed") {
                        errors.push(line.clone());
                    }

                    output.push(line.clone());

                    // Check for script completion indicators
                    if line.contains("Steam>") || line.contains("quit") {
                        completed = true;
                        break;
                    }
                }
                Ok(None) => {
                    completed = true;
                    break;
                }
                Err(_) => break,
            }
        }

        Ok(ScriptResult {
            success: completed && errors.is_empty(),
            commands_executed: expected_commands,
            output,
            errors,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_script_builder() {
        let script = ScriptBuilder::new()
            .login_anonymous()
            .force_install_dir("/games")
            .app_update(740, true)
            .quit()
            .build();

        assert!(script.contains("login anonymous"));
        assert!(script.contains("force_install_dir \"/games\""));
        assert!(script.contains("app_update 740 validate"));
        assert!(script.contains("quit"));
    }

    #[test]
    fn test_script_builder_workshop() {
        let script = ScriptBuilder::new()
            .login("user", Some("pass"))
            .workshop_download_batch(431960, &["123", "456", "789"])
            .quit()
            .build();

        assert!(script.contains("login user pass"));
        assert!(script.contains("workshop_download_item 431960 123"));
        assert!(script.contains("workshop_download_item 431960 456"));
        assert!(script.contains("workshop_download_item 431960 789"));
    }

    #[test]
    fn test_script_builder_beta() {
        let script = ScriptBuilder::new()
            .login_anonymous()
            .app_update_beta(730, "experimental", Some("secret"))
            .build();

        assert!(script.contains("-beta experimental"));
        assert!(script.contains("-betapassword secret"));
    }
}
