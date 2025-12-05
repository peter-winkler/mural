use anyhow::{anyhow, Context, Result};
use nix::sys::signal::{kill, Signal};
use nix::unistd::Pid;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use tokio::time::Duration;

use super::config::WallpaperConfig;

/// Check if a process with the given PID is still alive.
fn is_process_alive(pid: i32) -> bool {
    Path::new(&format!("/proc/{}", pid)).exists()
}

/// Send a signal to a process, returning Ok if successful or if process doesn't exist.
fn send_signal(pid: i32, signal: Signal) -> Result<()> {
    kill(Pid::from_raw(pid), signal).map_err(|e| anyhow!("Failed to send signal: {}", e))
}

/// Represents a compatibility warning from linux-wallpaperengine
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub struct WallpaperWarning {
    pub category: String,
    pub message: String,
}

/// Parse a line of output from linux-wallpaperengine and extract warnings
fn parse_warning(line: &str) -> Option<WallpaperWarning> {
    // Text objects not supported
    if line.contains("Text objects are not supported yet") {
        return Some(WallpaperWarning {
            category: "Unsupported Feature".to_string(),
            message: "Text objects are not supported".to_string(),
        });
    }

    // Unknown object type
    if line.contains("Unknown object type found") {
        // Try to extract the object name
        if let Some(name_start) = line.find("\"name\":\"") {
            let rest = &line[name_start + 8..];
            if let Some(name_end) = rest.find('"') {
                let name = &rest[..name_end];
                if !name.is_empty() {
                    return Some(WallpaperWarning {
                        category: "Unknown Object".to_string(),
                        message: format!("Unknown object type: {}", name),
                    });
                }
            }
        }
        return Some(WallpaperWarning {
            category: "Unknown Object".to_string(),
            message: "Unknown object type found".to_string(),
        });
    }

    // Script-based properties (complex animations)
    if line.contains("Found user setting with script value") {
        return Some(WallpaperWarning {
            category: "Limited Support".to_string(),
            message: "Complex scripted animations may not work correctly".to_string(),
        });
    }

    // Audio not supported
    if line.contains("audio") && line.to_lowercase().contains("not supported") {
        return Some(WallpaperWarning {
            category: "Unsupported Feature".to_string(),
            message: "Audio is not supported".to_string(),
        });
    }

    // Shader errors
    if line.contains("shader") && (line.contains("error") || line.contains("failed")) {
        return Some(WallpaperWarning {
            category: "Shader Error".to_string(),
            message: "Some visual effects may not render correctly".to_string(),
        });
    }

    None
}

pub struct WallpaperManager {
    current_process: Arc<Mutex<Option<Child>>>,
    current_pid: Arc<Mutex<Option<u32>>>, // PID of process we started (stored separately for reliable killing)
    current_wallpaper: Arc<Mutex<Option<String>>>,
    detected_pid: Arc<Mutex<Option<i32>>>, // PID of externally detected process
    preview_process: Arc<Mutex<Option<Child>>>, // Separate preview window process
    config: Arc<Mutex<WallpaperConfig>>,
    linux_wallpaperengine_path: PathBuf,
    /// Warnings from the current wallpaper
    warnings: Arc<Mutex<HashSet<WallpaperWarning>>>,
}

impl WallpaperManager {
    pub fn new() -> Result<Self> {
        let linux_wallpaperengine_path = Self::find_linux_wallpaperengine()?;

        Ok(Self {
            current_process: Arc::new(Mutex::new(None)),
            current_pid: Arc::new(Mutex::new(None)),
            current_wallpaper: Arc::new(Mutex::new(None)),
            detected_pid: Arc::new(Mutex::new(None)),
            preview_process: Arc::new(Mutex::new(None)),
            config: Arc::new(Mutex::new(WallpaperConfig::default())),
            linux_wallpaperengine_path,
            warnings: Arc::new(Mutex::new(HashSet::new())),
        })
    }

    /// Find the linux-wallpaperengine binary
    fn find_linux_wallpaperengine() -> Result<PathBuf> {
        // Check common installation paths
        let possible_paths = vec![
            PathBuf::from("/usr/bin/linux-wallpaperengine"),
            PathBuf::from("/usr/local/bin/linux-wallpaperengine"),
            PathBuf::from("/opt/linux-wallpaperengine/linux-wallpaperengine"),
        ];

        for path in possible_paths {
            if path.exists() {
                log::info!("Found linux-wallpaperengine at: {:?}", path);
                return Ok(path);
            }
        }

        // Try to find in PATH
        if let Ok(output) = Command::new("which").arg("linux-wallpaperengine").output() {
            if output.status.success() {
                let path_str = String::from_utf8_lossy(&output.stdout).trim().to_string();
                let path = PathBuf::from(path_str);
                if path.exists() {
                    log::info!("Found linux-wallpaperengine in PATH: {:?}", path);
                    return Ok(path);
                }
            }
        }

        Err(anyhow!(
            "linux-wallpaperengine not found. Please install it first."
        ))
    }

    /// Kill all running linux-wallpaperengine processes and reap our tracked children
    fn kill_all_wallpaper_processes(&self) -> Result<()> {
        // First, reap any Child processes we're tracking to prevent zombies
        // We need to take ownership and wait() on them before pkill kills them externally

        // Reap current_process if we have one
        if let Some(mut child) = self.current_process.lock().unwrap().take() {
            log::info!("Reaping tracked wallpaper process PID: {}", child.id());
            let _ = child.kill();  // Send kill signal
            let _ = child.wait();  // Reap the zombie
        }

        // Reap preview_process if we have one
        if let Some(mut child) = self.preview_process.lock().unwrap().take() {
            log::info!("Reaping tracked preview process PID: {}", child.id());
            let _ = child.kill();  // Send kill signal
            let _ = child.wait();  // Reap the zombie
        }

        // Clear other tracked state
        *self.current_pid.lock().unwrap() = None;
        *self.current_wallpaper.lock().unwrap() = None;
        *self.detected_pid.lock().unwrap() = None;

        // Now use pkill -9 to kill any remaining linux-wallpaperengine processes
        // (including any child processes spawned by the wrapper script)
        // Note: We use the exact binary name (not -f) to avoid killing our own app
        // which contains "wallpaper" in its name
        log::info!("Killing all linux-wallpaperengine processes");

        let output = Command::new("pkill")
            .arg("-9")  // SIGKILL
            .arg("-x")  // Exact match on process name only
            .arg("linux-wallpaper")  // pkill truncates to 15 chars
            .output();

        match output {
            Ok(result) => {
                if result.status.success() {
                    log::info!("Successfully killed linux-wallpaperengine processes");
                } else {
                    // Exit code 1 means no processes found, which is fine
                    log::debug!("No linux-wallpaperengine processes found to kill");
                }
            }
            Err(e) => {
                log::warn!("Failed to run pkill: {}", e);
            }
        }

        // Brief pause to ensure processes are fully terminated
        std::thread::sleep(Duration::from_millis(100));

        Ok(())
    }

    /// Start a wallpaper
    pub fn start_wallpaper<P: AsRef<Path>>(&self, wallpaper_path: P) -> Result<()> {
        // Kill ALL running linux-wallpaperengine processes first
        // This also reaps our tracked children and clears state
        self.kill_all_wallpaper_processes()?;

        // Clear previous warnings
        self.warnings.lock().unwrap().clear();

        let config = self.config.lock().unwrap();
        let args = config.to_cli_args(&wallpaper_path.as_ref().to_path_buf());

        log::info!(
            "Starting wallpaper: {:?} with args: {:?}",
            wallpaper_path.as_ref(),
            args
        );

        let mut cmd = Command::new(&self.linux_wallpaperengine_path);
        cmd.args(&args);

        // Capture stdout and stderr for logging
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());

        let mut child = cmd.spawn().context("Failed to start wallpaper process")?;

        let pid = child.id();
        log::info!("Wallpaper process started with PID: {}", pid);

        // Spawn threads to read stdout/stderr, log them, and collect warnings
        let warnings_clone = self.warnings.clone();
        if let Some(stdout) = child.stdout.take() {
            std::thread::spawn(move || {
                let reader = BufReader::new(stdout);
                for line in reader.lines() {
                    match line {
                        Ok(line) => {
                            log::info!("[wallpaper] {}", line);
                            if let Some(warning) = parse_warning(&line) {
                                warnings_clone.lock().unwrap().insert(warning);
                            }
                        }
                        Err(_) => break,
                    }
                }
            });
        }

        let warnings_clone = self.warnings.clone();
        if let Some(stderr) = child.stderr.take() {
            std::thread::spawn(move || {
                let reader = BufReader::new(stderr);
                for line in reader.lines() {
                    match line {
                        Ok(line) => {
                            log::warn!("[wallpaper] {}", line);
                            if let Some(warning) = parse_warning(&line) {
                                warnings_clone.lock().unwrap().insert(warning);
                            }
                        }
                        Err(_) => break,
                    }
                }
            });
        }

        *self.current_process.lock().unwrap() = Some(child);
        *self.current_pid.lock().unwrap() = Some(pid);  // Store PID separately for reliable killing
        *self.current_wallpaper.lock().unwrap() =
            Some(wallpaper_path.as_ref().to_string_lossy().to_string());
        *self.detected_pid.lock().unwrap() = None;  // Clear detected PID since we're managing this process

        Ok(())
    }

    /// Stop the current wallpaper
    pub fn stop_wallpaper(&self) -> Result<()> {
        // First try to use the stored PID (most reliable)
        let stored_pid = self.current_pid.lock().unwrap().take();

        if let Some(pid) = stored_pid {
            log::info!("Stopping wallpaper process with stored PID: {}", pid);

            // Try graceful termination first
            if let Err(e) = kill(Pid::from_raw(pid as i32), Signal::SIGTERM) {
                log::warn!("Failed to send SIGTERM to PID {}: {}", pid, e);
            } else {
                // Wait a bit for graceful shutdown
                std::thread::sleep(Duration::from_millis(500));

                // Check if still running and force kill if needed
                let proc_path = format!("/proc/{}", pid);
                if std::path::Path::new(&proc_path).exists() {
                    log::warn!("Process {} still running, sending SIGKILL", pid);
                    let _ = kill(Pid::from_raw(pid as i32), Signal::SIGKILL);
                    std::thread::sleep(Duration::from_millis(100));
                }
            }

            // Clean up the Child handle if we have one
            if let Some(mut child) = self.current_process.lock().unwrap().take() {
                let _ = child.wait();  // Reap the zombie
            }

            *self.current_wallpaper.lock().unwrap() = None;
            *self.detected_pid.lock().unwrap() = None;
            return Ok(());
        }

        // Fallback: try to use the Child handle directly
        let mut process_guard = self.current_process.lock().unwrap();

        // First check if we have a process started by the app
        if let Some(mut child) = process_guard.take() {
            let pid = child.id();
            log::info!("Stopping wallpaper process with PID: {}", pid);

            // Try graceful termination first
            if let Err(e) = kill(Pid::from_raw(pid as i32), Signal::SIGTERM) {
                log::warn!("Failed to send SIGTERM: {}", e);
            }

            // Wait a bit for graceful shutdown
            std::thread::sleep(Duration::from_millis(500));

            // Force kill if still running
            match child.try_wait() {
                Ok(Some(_)) => {
                    log::info!("Wallpaper process terminated gracefully");
                    // Process already exited, but we still need to reap it
                    let _ = child.wait();
                }
                Ok(None) => {
                    log::warn!("Process still running, sending SIGKILL");
                    let _ = child.kill();
                    let _ = child.wait();
                }
                Err(e) => {
                    log::error!("Error checking process status: {}", e);
                    // Try to wait anyway to prevent zombies
                    let _ = child.wait();
                }
            }

            *self.current_wallpaper.lock().unwrap() = None;
            *self.detected_pid.lock().unwrap() = None;
        } else {
            // Check if we have a detected external process
            let mut detected_pid_guard = self.detected_pid.lock().unwrap();
            if let Some(pid) = detected_pid_guard.take() {
                log::info!("Stopping detected wallpaper process with PID: {}", pid);

                // Try graceful termination first
                if let Err(e) = kill(Pid::from_raw(pid), Signal::SIGTERM) {
                    log::warn!("Failed to send SIGTERM: {}", e);
                } else {
                    // Wait a bit for graceful shutdown
                    std::thread::sleep(Duration::from_millis(500));

                    // Check if process still exists and force kill if needed
                    if kill(Pid::from_raw(pid), Signal::SIGTERM).is_ok() {
                        log::warn!("Process still running, sending SIGKILL");
                        let _ = kill(Pid::from_raw(pid), Signal::SIGKILL);
                    }
                }

                *self.current_wallpaper.lock().unwrap() = None;
            }
        }

        Ok(())
    }

    /// Get the PID of the current wallpaper process (either managed or detected).
    fn get_wallpaper_pid(&self) -> Option<i32> {
        // First check our managed process
        if let Some(pid) = *self.current_pid.lock().unwrap() {
            return Some(pid as i32);
        }

        // Fallback to Child handle
        if let Some(ref child) = *self.current_process.lock().unwrap() {
            return Some(child.id() as i32);
        }

        // Check detected external process
        *self.detected_pid.lock().unwrap()
    }

    /// Send a signal to the current wallpaper process.
    fn send_signal_to_wallpaper(&self, signal: Signal, action: &str) -> Result<()> {
        if let Some(pid) = self.get_wallpaper_pid() {
            log::info!("{} wallpaper process with PID: {}", action, pid);
            send_signal(pid, signal).context(format!("Failed to {} wallpaper", action.to_lowercase()))?;
        }
        Ok(())
    }

    /// Pause the current wallpaper
    pub fn pause_wallpaper(&self) -> Result<()> {
        self.send_signal_to_wallpaper(Signal::SIGSTOP, "Pausing")
    }

    /// Resume the current wallpaper
    pub fn resume_wallpaper(&self) -> Result<()> {
        self.send_signal_to_wallpaper(Signal::SIGCONT, "Resuming")
    }

    /// Clear all wallpaper-related state.
    fn clear_wallpaper_state(&self) {
        *self.current_pid.lock().unwrap() = None;
        *self.current_process.lock().unwrap() = None;
        *self.current_wallpaper.lock().unwrap() = None;
        *self.detected_pid.lock().unwrap() = None;
    }

    /// Check if a wallpaper is currently running
    pub fn is_running(&self) -> bool {
        // First check using our stored PID (most reliable)
        if let Some(pid) = *self.current_pid.lock().unwrap() {
            if is_process_alive(pid as i32) {
                return true;
            }
            // Process died - clean up state
            log::warn!("Wallpaper process (PID {}) has exited", pid);
            self.clear_wallpaper_state();
        }

        // Fallback: check our managed process handle
        {
            let mut process_guard = self.current_process.lock().unwrap();
            if let Some(ref mut child) = *process_guard {
                match child.try_wait() {
                    Ok(Some(status)) => {
                        log::warn!("Wallpaper process exited with status: {:?}", status);
                        drop(process_guard);
                        self.clear_wallpaper_state();
                    }
                    Ok(None) => return true,
                    Err(e) => {
                        log::error!("Error checking process status: {}", e);
                        drop(process_guard);
                        self.clear_wallpaper_state();
                    }
                }
            }
        }

        // Check for detected external process
        if let Some(pid) = *self.detected_pid.lock().unwrap() {
            if is_process_alive(pid) {
                return true;
            }
            // Process died - clean up
            self.clear_wallpaper_state();
        }

        false
    }

    /// Get the current wallpaper path
    pub fn get_current_wallpaper(&self) -> Option<String> {
        self.current_wallpaper.lock().unwrap().clone()
    }

    /// Detect if linux-wallpaperengine is already running and get the wallpaper info
    pub fn detect_running_wallpaper(&self) -> Result<Option<String>> {
        // Use pgrep to find linux-wallpaperengine processes
        let output = Command::new("pgrep")
            .arg("-a")  // Show full command line
            .arg("linux-wallpaper")
            .output()
            .context("Failed to run pgrep")?;

        if !output.status.success() {
            // No process found, clear detected PID
            *self.detected_pid.lock().unwrap() = None;
            return Ok(None);
        }

        let stdout = String::from_utf8_lossy(&output.stdout);

        // Parse the process list to find workshop ID or path
        for line in stdout.lines() {
            if line.contains("linux-wallpaperengine") {
                let parts: Vec<&str> = line.split_whitespace().collect();

                // First part is the PID
                if let Some(pid_str) = parts.first() {
                    if let Ok(pid) = pid_str.parse::<i32>() {
                        // Extract the last argument which should be the workshop ID or path
                        if let Some(last_arg) = parts.last() {
                            // Check if it's a workshop ID (numeric) or a path
                            if last_arg.parse::<u64>().is_ok() {
                                log::info!("Detected running wallpaper with PID {} and workshop ID: {}", pid, last_arg);
                                *self.detected_pid.lock().unwrap() = Some(pid);
                                return Ok(Some(last_arg.to_string()));
                            } else if PathBuf::from(last_arg).exists() {
                                log::info!("Detected running wallpaper with PID {} at path: {}", pid, last_arg);
                                *self.detected_pid.lock().unwrap() = Some(pid);
                                return Ok(Some(last_arg.to_string()));
                            }
                        }
                    }
                }
            }
        }

        // No valid wallpaper found, clear detected PID
        *self.detected_pid.lock().unwrap() = None;
        Ok(None)
    }

    /// Update configuration
    pub fn update_config(&self, config: WallpaperConfig) {
        *self.config.lock().unwrap() = config;
    }

    /// Get current configuration
    pub fn get_config(&self) -> WallpaperConfig {
        self.config.lock().unwrap().clone()
    }

    /// Get the path to linux-wallpaperengine binary
    pub fn get_linux_wallpaperengine_path(&self) -> String {
        self.linux_wallpaperengine_path.to_string_lossy().to_string()
    }

    /// Start a preview window for a wallpaper
    /// This opens the wallpaper in a separate window (not on desktop)
    pub fn start_preview<P: AsRef<Path>>(&self, wallpaper_path: P) -> Result<()> {
        // Kill ALL running linux-wallpaperengine processes first
        // This also reaps our tracked children and clears state
        self.kill_all_wallpaper_processes()?;

        // Clear previous warnings
        self.warnings.lock().unwrap().clear();

        let config = self.config.lock().unwrap();

        // Build args for window mode preview (no --screen-root)
        let mut args = vec![
            wallpaper_path.as_ref().to_string_lossy().to_string(),
            "--fps".to_string(),
            config.fps.to_string(),
            "--silent".to_string(),  // Mute previews by default
        ];

        if !config.mouse_input_enabled {
            args.push("--disable-mouse".to_string());
        }

        log::info!(
            "Starting wallpaper preview: {:?} with args: {:?}",
            wallpaper_path.as_ref(),
            args
        );

        let mut cmd = Command::new(&self.linux_wallpaperengine_path);
        cmd.args(&args);
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());

        let mut child = cmd.spawn().context("Failed to start preview process")?;

        let pid = child.id();
        log::info!("Preview process started with PID: {}", pid);

        // Spawn threads to read stdout/stderr and collect warnings
        let warnings_clone = self.warnings.clone();
        if let Some(stdout) = child.stdout.take() {
            std::thread::spawn(move || {
                let reader = BufReader::new(stdout);
                for line in reader.lines() {
                    match line {
                        Ok(line) => {
                            log::info!("[preview] {}", line);
                            if let Some(warning) = parse_warning(&line) {
                                warnings_clone.lock().unwrap().insert(warning);
                            }
                        }
                        Err(_) => break,
                    }
                }
            });
        }

        let warnings_clone = self.warnings.clone();
        if let Some(stderr) = child.stderr.take() {
            std::thread::spawn(move || {
                let reader = BufReader::new(stderr);
                for line in reader.lines() {
                    match line {
                        Ok(line) => {
                            log::warn!("[preview] {}", line);
                            if let Some(warning) = parse_warning(&line) {
                                warnings_clone.lock().unwrap().insert(warning);
                            }
                        }
                        Err(_) => break,
                    }
                }
            });
        }

        *self.preview_process.lock().unwrap() = Some(child);

        Ok(())
    }

    /// Get all warnings from the current wallpaper/preview
    pub fn get_warnings(&self) -> Vec<WallpaperWarning> {
        self.warnings.lock().unwrap().iter().cloned().collect()
    }

    /// Clear all warnings
    pub fn clear_warnings(&self) {
        self.warnings.lock().unwrap().clear();
    }

    /// Stop the preview window
    pub fn stop_preview(&self) -> Result<()> {
        let mut process_guard = self.preview_process.lock().unwrap();

        if let Some(mut child) = process_guard.take() {
            let pid = child.id();
            log::info!("Stopping preview process with PID: {}", pid);

            // Try graceful termination first
            if let Err(e) = kill(Pid::from_raw(pid as i32), Signal::SIGTERM) {
                log::warn!("Failed to send SIGTERM to preview: {}", e);
            }

            // Wait a bit for graceful shutdown
            std::thread::sleep(Duration::from_millis(200));

            // Force kill if still running
            match child.try_wait() {
                Ok(Some(_)) => {
                    log::info!("Preview process terminated gracefully");
                    let _ = child.wait();
                }
                Ok(None) => {
                    log::warn!("Preview still running, sending SIGKILL");
                    let _ = child.kill();
                    let _ = child.wait();
                }
                Err(e) => {
                    log::error!("Error checking preview status: {}", e);
                    let _ = child.wait();
                }
            }
        }

        Ok(())
    }

    /// Check if a preview is currently running
    pub fn is_preview_running(&self) -> bool {
        self.preview_process.lock().unwrap().is_some()
    }

}

impl Default for WallpaperManager {
    fn default() -> Self {
        Self::new().expect("Failed to create WallpaperManager")
    }
}

impl Drop for WallpaperManager {
    fn drop(&mut self) {
        let _ = self.stop_preview();
        let _ = self.stop_wallpaper();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_find_wallpaperengine() {
        let result = WallpaperManager::find_linux_wallpaperengine();
        println!("linux-wallpaperengine found: {}", result.is_ok());
    }
}
