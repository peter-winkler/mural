use anyhow::{anyhow, Context, Result};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::mpsc;

use crate::output::{parse_auth_state, parse_download_state, AuthState, DownloadState};

/// Result of waiting for authentication
#[derive(Debug, Clone)]
pub enum AuthResult {
    /// Login successful (cached credentials worked)
    Success,
    /// Password is required (no cached credentials)
    PasswordRequired,
    /// Authentication failed with reason
    Failed(String),
}

/// Represents a running SteamCMD session
pub struct Session {
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    output_rx: mpsc::UnboundedReceiver<String>,
    steamcmd_path: PathBuf,
    install_dir: PathBuf,
}

impl Session {
    /// Create a new SteamCMD session
    pub async fn new(steamcmd_path: impl AsRef<Path>, install_dir: impl AsRef<Path>) -> Result<Self> {
        let steamcmd_path = steamcmd_path.as_ref().to_path_buf();
        let install_dir = install_dir.as_ref().to_path_buf();

        if !steamcmd_path.exists() {
            return Err(anyhow!("SteamCMD not found at {:?}", steamcmd_path));
        }

        let steamcmd_dir = steamcmd_path
            .parent()
            .ok_or_else(|| anyhow!("Invalid SteamCMD path"))?;

        log::info!("Starting SteamCMD from: {:?}", steamcmd_dir);
        log::info!("Install directory: {:?}", install_dir);

        // Start SteamCMD process
        let mut cmd = Command::new(&steamcmd_path);
        cmd.current_dir(steamcmd_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let mut child = cmd.spawn().context("Failed to spawn SteamCMD")?;
        let pid = child.id();
        log::info!("SteamCMD process spawned with PID: {:?}", pid);

        let stdin = child.stdin.take().context("Failed to open stdin")?;
        let stdout = child.stdout.take().context("Failed to open stdout")?;
        let stderr = child.stderr.take().context("Failed to open stderr")?;

        // Create channel for output lines
        let (output_tx, output_rx) = mpsc::unbounded_channel();

        // Spawn stdout monitoring task
        let output_tx_clone = output_tx.clone();
        tokio::spawn(async move {
            let reader = BufReader::new(stdout);
            let mut lines = reader.lines();
            while let Ok(Some(line)) = lines.next_line().await {
                log::debug!("SteamCMD stdout: {}", line);
                let _ = output_tx_clone.send(line);
            }
        });

        // Spawn stderr monitoring task
        tokio::spawn(async move {
            let reader = BufReader::new(stderr);
            let mut lines = reader.lines();
            while let Ok(Some(line)) = lines.next_line().await {
                log::warn!("SteamCMD stderr: {}", line);
                let _ = output_tx.send(line);
            }
        });

        let mut session = Self {
            child: Some(child),
            stdin: Some(stdin),
            output_rx,
            steamcmd_path,
            install_dir: install_dir.clone(),
        };

        // Send initial setup commands
        session
            .send_command("@sSteamCmdForcePlatformType windows")
            .await?;
        session
            .send_command(&format!("force_install_dir {}", install_dir.display()))
            .await?;

        log::info!("SteamCMD session initialized");
        Ok(session)
    }

    /// Send a command to SteamCMD
    pub async fn send_command(&mut self, command: &str) -> Result<()> {
        let stdin = self.stdin.as_mut().ok_or_else(|| anyhow!("stdin not available"))?;

        stdin.write_all(command.as_bytes()).await?;
        stdin.write_all(b"\n").await?;
        stdin.flush().await?;

        log::info!("Sent command: {}", command);
        Ok(())
    }

    /// Read output lines with optional timeout
    pub async fn read_output(&mut self, timeout: std::time::Duration) -> Result<Vec<String>> {
        let mut lines = Vec::new();
        let deadline = tokio::time::Instant::now() + timeout;

        while tokio::time::Instant::now() < deadline {
            match tokio::time::timeout_at(deadline, self.output_rx.recv()).await {
                Ok(Some(line)) => lines.push(line),
                Ok(None) => break, // Channel closed
                Err(_) => break,   // Timeout
            }
        }

        Ok(lines)
    }

    /// Receive a single line from the output
    ///
    /// Returns None if the channel is closed
    pub async fn recv_line(&mut self) -> Option<String> {
        self.output_rx.recv().await
    }

    /// Get the install directory
    pub fn install_dir(&self) -> &Path {
        &self.install_dir
    }

    /// Wait for a specific authentication state
    pub async fn wait_for_auth_state(
        &mut self,
        target: AuthState,
        timeout: std::time::Duration,
    ) -> Result<bool> {
        let deadline = tokio::time::Instant::now() + timeout;

        while tokio::time::Instant::now() < deadline {
            match tokio::time::timeout_at(deadline, self.output_rx.recv()).await {
                Ok(Some(line)) => {
                    if let Some(state) = parse_auth_state(&line) {
                        log::debug!("Auth state detected: {:?}", state);
                        if state == target {
                            return Ok(true);
                        }
                        // Check for failure states
                        if state == AuthState::InvalidPassword {
                            return Err(anyhow!("Invalid password"));
                        }
                    }
                }
                Ok(None) => break,
                Err(_) => break,
            }
        }

        Ok(false)
    }

    /// Wait for either successful login (cached credentials) or password prompt
    ///
    /// This is used for the two-phase authentication flow:
    /// 1. Send `login username` (no password)
    /// 2. Wait to see if cached credentials work OR if password is needed
    pub async fn wait_for_auth_state_or_password_prompt(
        &mut self,
        timeout: std::time::Duration,
    ) -> Result<AuthResult> {
        let deadline = tokio::time::Instant::now() + timeout;

        while tokio::time::Instant::now() < deadline {
            match tokio::time::timeout_at(deadline, self.output_rx.recv()).await {
                Ok(Some(line)) => {
                    log::debug!("Auth check line: {}", line);

                    // Check for password prompt - this means cached credentials don't exist
                    // SteamCMD outputs "password:" when it needs a password
                    if line.to_lowercase().contains("password:") ||
                       line.contains("Cached credentials not found") {
                        log::debug!("Password prompt detected");
                        return Ok(AuthResult::PasswordRequired);
                    }

                    // Check for successful login
                    if let Some(state) = parse_auth_state(&line) {
                        log::debug!("Auth state detected: {:?}", state);
                        match state {
                            AuthState::LoginSuccess => {
                                return Ok(AuthResult::Success);
                            }
                            AuthState::InvalidPassword => {
                                return Ok(AuthResult::Failed("Invalid password".to_string()));
                            }
                            _ => {}
                        }
                    }
                }
                Ok(None) => break,
                Err(_) => break,
            }
        }

        // Timeout - assume password is required
        log::debug!("Auth check timed out, assuming password required");
        Ok(AuthResult::PasswordRequired)
    }

    /// Wait for download to complete
    pub async fn wait_for_download(
        &mut self,
        workshop_id: &str,
        timeout: std::time::Duration,
    ) -> Result<PathBuf> {
        let deadline = tokio::time::Instant::now() + timeout;

        while tokio::time::Instant::now() < deadline {
            match tokio::time::timeout_at(deadline, self.output_rx.recv()).await {
                Ok(Some(line)) => {
                    if let Some(state) = parse_download_state(&line) {
                        match state {
                            DownloadState::Complete(id, path) if id == workshop_id => {
                                log::info!("Download complete: {} -> {:?}", id, path);
                                return Ok(path);
                            }
                            DownloadState::Failed(id) if id == workshop_id => {
                                return Err(anyhow!("Download failed for {}", id));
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

    /// Gracefully close the session
    pub async fn close(&mut self) -> Result<()> {
        log::info!("Closing SteamCMD session");

        if let Err(e) = self.send_command("quit").await {
            log::warn!("Failed to send quit command: {}", e);
        }

        // Wait for SteamCMD to exit gracefully and write credential cache
        if let Some(mut child) = self.child.take() {
            // Give SteamCMD up to 5 seconds to exit gracefully
            match tokio::time::timeout(
                tokio::time::Duration::from_secs(5),
                child.wait()
            ).await {
                Ok(Ok(status)) => {
                    log::info!("SteamCMD exited with status: {}", status);
                }
                Ok(Err(e)) => {
                    log::warn!("Error waiting for SteamCMD: {}", e);
                }
                Err(_) => {
                    // Timeout - force kill
                    log::warn!("SteamCMD did not exit gracefully, killing process");
                    if let Err(e) = child.kill().await {
                        log::warn!("Failed to kill child process: {}", e);
                    }
                }
            }
        }

        Ok(())
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = std::sync::mpsc::channel::<()>().0.send(());
            // Try to kill the process in blocking context
            let _ = futures::executor::block_on(child.kill());
        }
    }
}
