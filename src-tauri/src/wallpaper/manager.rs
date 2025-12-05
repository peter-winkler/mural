use anyhow::{anyhow, Context, Result};
use nix::sys::signal::{kill, Signal};
use nix::unistd::Pid;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use tokio::time::Duration;

use super::config::WallpaperConfig;

pub struct WallpaperManager {
    current_process: Arc<Mutex<Option<Child>>>,
    current_pid: Arc<Mutex<Option<u32>>>,  // PID of process we started (stored separately for reliable killing)
    current_wallpaper: Arc<Mutex<Option<String>>>,
    detected_pid: Arc<Mutex<Option<i32>>>,  // PID of externally detected process
    preview_process: Arc<Mutex<Option<Child>>>,  // Separate preview window process
    config: Arc<Mutex<WallpaperConfig>>,
    linux_wallpaperengine_path: PathBuf,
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

        // Spawn threads to read stdout/stderr and log them
        if let Some(stdout) = child.stdout.take() {
            std::thread::spawn(move || {
                let reader = BufReader::new(stdout);
                for line in reader.lines() {
                    match line {
                        Ok(line) => log::info!("[wallpaper] {}", line),
                        Err(_) => break,
                    }
                }
            });
        }

        if let Some(stderr) = child.stderr.take() {
            std::thread::spawn(move || {
                let reader = BufReader::new(stderr);
                for line in reader.lines() {
                    match line {
                        Ok(line) => log::warn!("[wallpaper] {}", line),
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

    /// Pause the current wallpaper
    pub fn pause_wallpaper(&self) -> Result<()> {
        let process_guard = self.current_process.lock().unwrap();

        // First check if we have a process started by the app
        if let Some(child) = process_guard.as_ref() {
            let pid = child.id();
            log::info!("Pausing wallpaper process with PID: {}", pid);

            kill(Pid::from_raw(pid as i32), Signal::SIGSTOP)
                .context("Failed to pause wallpaper")?;
        } else {
            // Check if we have a detected external process
            let detected_pid_guard = self.detected_pid.lock().unwrap();
            if let Some(pid) = *detected_pid_guard {
                log::info!("Pausing detected wallpaper process with PID: {}", pid);

                kill(Pid::from_raw(pid), Signal::SIGSTOP)
                    .context("Failed to pause detected wallpaper")?;
            }
        }

        Ok(())
    }

    /// Resume the current wallpaper
    pub fn resume_wallpaper(&self) -> Result<()> {
        let process_guard = self.current_process.lock().unwrap();

        // First check if we have a process started by the app
        if let Some(child) = process_guard.as_ref() {
            let pid = child.id();
            log::info!("Resuming wallpaper process with PID: {}", pid);

            kill(Pid::from_raw(pid as i32), Signal::SIGCONT)
                .context("Failed to resume wallpaper")?;
        } else {
            // Check if we have a detected external process
            let detected_pid_guard = self.detected_pid.lock().unwrap();
            if let Some(pid) = *detected_pid_guard {
                log::info!("Resuming detected wallpaper process with PID: {}", pid);

                kill(Pid::from_raw(pid), Signal::SIGCONT)
                    .context("Failed to resume detected wallpaper")?;
            }
        }

        Ok(())
    }

    /// Check if a wallpaper is currently running
    pub fn is_running(&self) -> bool {
        // First check using our stored PID (most reliable)
        {
            let current_pid = self.current_pid.lock().unwrap();
            if let Some(pid) = *current_pid {
                let proc_path = format!("/proc/{}", pid);
                if std::path::Path::new(&proc_path).exists() {
                    return true;
                } else {
                    // Process died - clean up state
                    log::warn!("Wallpaper process (PID {}) has exited", pid);
                    drop(current_pid);
                    *self.current_pid.lock().unwrap() = None;
                    *self.current_process.lock().unwrap() = None;
                    *self.current_wallpaper.lock().unwrap() = None;
                    // Don't return yet, check detected_pid below
                }
            }
        }

        // Fallback: check our managed process handle
        {
            let mut process_guard = self.current_process.lock().unwrap();
            if let Some(ref mut child) = *process_guard {
                // Try to check if process is still running
                match child.try_wait() {
                    Ok(Some(status)) => {
                        // Process has exited - clean up state
                        log::warn!("Wallpaper process exited with status: {:?}", status);
                        drop(process_guard);
                        *self.current_process.lock().unwrap() = None;
                        *self.current_pid.lock().unwrap() = None;
                        *self.current_wallpaper.lock().unwrap() = None;
                        // Don't return yet, check detected_pid below
                    }
                    Ok(None) => {
                        // Process is still running
                        return true;
                    }
                    Err(e) => {
                        log::error!("Error checking process status: {}", e);
                        // Assume it's dead if we can't check
                        drop(process_guard);
                        *self.current_process.lock().unwrap() = None;
                        *self.current_pid.lock().unwrap() = None;
                        *self.current_wallpaper.lock().unwrap() = None;
                    }
                }
            }
        }

        // Check for detected external process
        let detected_pid = self.detected_pid.lock().unwrap();
        if let Some(pid) = *detected_pid {
            // Check if the detected process is still alive
            let proc_path = format!("/proc/{}", pid);
            if std::path::Path::new(&proc_path).exists() {
                return true;
            } else {
                // Process died - clean up
                drop(detected_pid);
                *self.detected_pid.lock().unwrap() = None;
                *self.current_wallpaper.lock().unwrap() = None;
            }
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

        let child = Command::new(&self.linux_wallpaperengine_path)
            .args(&args)
            .spawn()
            .context("Failed to start preview process")?;

        let pid = child.id();
        log::info!("Preview process started with PID: {}", pid);

        *self.preview_process.lock().unwrap() = Some(child);

        Ok(())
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
