use anyhow::{anyhow, Context, Result};
use nix::sys::signal::{kill, Signal};
use nix::unistd::Pid;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use tokio::time::Duration;

use super::config::WallpaperConfig;
use crate::system::SystemService;

/// Check if a process with the given PID is still alive.
fn is_process_alive(pid: i32) -> bool {
    Path::new(&format!("/proc/{}", pid)).exists()
}

/// Get the current user's UID by reading /proc/self/status
fn get_current_uid() -> u32 {
    if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
        if let Some(line) = status.lines().find(|l| l.starts_with("Uid:")) {
            // Format: "Uid:\treal\teffective\tsaved\tfs"
            if let Some(uid_str) = line.split_whitespace().nth(1) {
                if let Ok(uid) = uid_str.parse() {
                    return uid;
                }
            }
        }
    }
    // Fallback to 1000 (typical first user UID)
    1000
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

/// Parse a line of output from linux-wallpaperengine and extract warnings.
/// Currently unused as we use fire-and-forget for process spawning.
#[allow(dead_code)]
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
    config: Arc<Mutex<WallpaperConfig>>,
    linux_wallpaperengine_path: PathBuf,
    /// Warnings from the current wallpaper
    warnings: Arc<Mutex<HashSet<WallpaperWarning>>>,
    /// Whether wallpaper is currently managed by systemd service
    using_service: Arc<Mutex<bool>>,
}

impl WallpaperManager {
    pub fn new() -> Result<Self> {
        let linux_wallpaperengine_path = Self::find_linux_wallpaperengine()?;

        // Check if service is currently running (e.g., on app startup after login)
        let service_running = SystemService::is_service_running();

        Ok(Self {
            current_process: Arc::new(Mutex::new(None)),
            current_pid: Arc::new(Mutex::new(None)),
            current_wallpaper: Arc::new(Mutex::new(None)),
            detected_pid: Arc::new(Mutex::new(None)),
            config: Arc::new(Mutex::new(WallpaperConfig::load())),
            linux_wallpaperengine_path,
            warnings: Arc::new(Mutex::new(HashSet::new())),
            using_service: Arc::new(Mutex::new(service_running)),
        })
    }

    /// Check if wallpaper is currently managed by systemd service
    pub fn is_using_service(&self) -> bool {
        *self.using_service.lock().unwrap()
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

    /// Ensure critical display environment variables are set for child process.
    /// Some app launchers (like Vicinae) may not pass these correctly.
    /// NOTE: This function is no longer used - we now pass env vars directly in shell command.
    #[allow(dead_code)]
    fn ensure_display_env(cmd: &mut Command) {
        // DISPLAY - X11 display server
        if std::env::var("DISPLAY").is_err() {
            cmd.env("DISPLAY", ":0");
            log::debug!("Setting DISPLAY=:0 (was not set)");
        }

        // WAYLAND_DISPLAY - Wayland display server
        if std::env::var("WAYLAND_DISPLAY").is_err() {
            cmd.env("WAYLAND_DISPLAY", "wayland-1");
            log::debug!("Setting WAYLAND_DISPLAY=wayland-1 (was not set)");
        }

        // XDG_RUNTIME_DIR - Required for Wayland socket access
        if std::env::var("XDG_RUNTIME_DIR").is_err() {
            // Use current user's runtime dir - read UID from /proc/self/status
            if let Ok(uid_str) = std::fs::read_to_string("/proc/self/status") {
                if let Some(line) = uid_str.lines().find(|l| l.starts_with("Uid:")) {
                    // Format: "Uid:\treal\teffective\tsaved\tfs"
                    if let Some(uid) = line.split_whitespace().nth(1) {
                        let runtime_dir = format!("/run/user/{}", uid);
                        cmd.env("XDG_RUNTIME_DIR", &runtime_dir);
                        log::debug!("Setting XDG_RUNTIME_DIR={} (was not set)", runtime_dir);
                    }
                }
            }
        }

        // HYPRLAND_INSTANCE_SIGNATURE - Required for Hyprland
        if let Ok(sig) = std::env::var("HYPRLAND_INSTANCE_SIGNATURE") {
            cmd.env("HYPRLAND_INSTANCE_SIGNATURE", sig);
        }
    }

    /// Kill all running linux-wallpaperengine processes and reap our tracked children
    fn kill_all_wallpaper_processes(&self) -> Result<()> {
        // Reap current_process if we have one
        if let Some(mut child) = self.current_process.lock().unwrap().take() {
            log::info!("Reaping tracked wallpaper process PID: {}", child.id());
            let _ = child.kill();
            let _ = child.wait();
        }

        // Clear tracked state
        *self.current_pid.lock().unwrap() = None;
        *self.current_wallpaper.lock().unwrap() = None;
        *self.detected_pid.lock().unwrap() = None;

        // Use pkill -f to kill any remaining linux-wallpaperengine processes
        // This uses full command line matching to catch both wrapper scripts and binaries
        log::info!("Killing all linux-wallpaperengine processes");

        // First try SIGTERM for graceful shutdown
        let _ = Command::new("pkill")
            .arg("-15")  // SIGTERM
            .arg("-f")   // Full command line match
            .arg("linux-wallpaperengine")
            .output();

        // Brief pause for graceful shutdown
        std::thread::sleep(Duration::from_millis(200));

        // Then SIGKILL to ensure they're dead
        let output = Command::new("pkill")
            .arg("-9")   // SIGKILL
            .arg("-f")   // Full command line match
            .arg("linux-wallpaperengine")
            .output();

        match output {
            Ok(result) => {
                if result.status.success() {
                    log::info!("Successfully killed linux-wallpaperengine processes");
                } else {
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

    /// Start a wallpaper - uses systemd service if installed, otherwise direct spawn
    pub fn start_wallpaper<P: AsRef<Path>>(&self, wallpaper_path: P) -> Result<()> {
        // Clear previous warnings
        self.warnings.lock().unwrap().clear();

        // Check if systemd service is installed
        let service_status = SystemService::get_service_status();

        if service_status.installed {
            // Use systemd service to manage the wallpaper
            self.start_via_service(&wallpaper_path)
        } else {
            // Fallback to direct spawning
            self.start_direct(&wallpaper_path)
        }
    }

    /// Start wallpaper via systemd service
    fn start_via_service<P: AsRef<Path>>(&self, wallpaper_path: P) -> Result<()> {
        log::info!(
            "Starting wallpaper via systemd service: {:?}",
            wallpaper_path.as_ref()
        );

        // Stop any currently running service/processes first
        if SystemService::is_service_running() {
            log::info!("Stopping current service before starting new wallpaper");
            if let Err(e) = SystemService::stop_service() {
                log::warn!("Failed to stop service: {}", e);
            }
            // Brief wait for clean shutdown
            std::thread::sleep(Duration::from_millis(300));
        }

        // Also clean up any stray direct-spawned processes
        self.cleanup_direct_processes();

        // Start the service (it will read the updated config file)
        SystemService::start_service()
            .context("Failed to start systemd service")?;

        // Update our tracking state
        *self.using_service.lock().unwrap() = true;
        *self.current_wallpaper.lock().unwrap() =
            Some(wallpaper_path.as_ref().to_string_lossy().to_string());
        *self.current_process.lock().unwrap() = None;
        *self.current_pid.lock().unwrap() = None;
        *self.detected_pid.lock().unwrap() = None;

        log::info!("Wallpaper started via systemd service");
        Ok(())
    }

    /// Start wallpaper directly (fallback when service not installed)
    fn start_direct<P: AsRef<Path>>(&self, wallpaper_path: P) -> Result<()> {
        // Kill ALL running linux-wallpaperengine processes first
        // This also reaps our tracked children and clears state
        self.kill_all_wallpaper_processes()?;

        let config = self.config.lock().unwrap();
        let args = config.to_cli_args(&wallpaper_path.as_ref().to_path_buf());

        log::info!(
            "Starting wallpaper directly: {:?} with args: {:?}",
            wallpaper_path.as_ref(),
            args
        );

        // Use setsid to create a new session and fully detach the process.
        // This ensures the wallpaper keeps running after the app closes.
        // We spawn via sh -c to properly handle the setsid and redirection.
        let wallpaper_path_str = self.linux_wallpaperengine_path.to_string_lossy();

        // Quote args that might contain spaces (like paths)
        let args_str = args.iter()
            .map(|a| {
                if a.contains(' ') || a.contains('\'') || a.contains('"') {
                    format!("'{}'", a.replace('\'', "'\\''"))
                } else {
                    a.clone()
                }
            })
            .collect::<Vec<_>>()
            .join(" ");

        // Build environment export string for display variables
        // These must be exported inside the shell command since setsid creates a new session
        let display = std::env::var("DISPLAY").unwrap_or_else(|_| ":0".to_string());
        let wayland = std::env::var("WAYLAND_DISPLAY").unwrap_or_else(|_| "wayland-1".to_string());
        let xdg_runtime = std::env::var("XDG_RUNTIME_DIR")
            .unwrap_or_else(|_| format!("/run/user/{}", get_current_uid()));
        let hyprland_sig = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").unwrap_or_default();

        // Build the shell command with setsid for full detachment
        // Include environment exports to ensure display access works
        let shell_cmd = format!(
            "DISPLAY='{}' WAYLAND_DISPLAY='{}' XDG_RUNTIME_DIR='{}' HYPRLAND_INSTANCE_SIGNATURE='{}' setsid '{}' {} </dev/null >/dev/null 2>&1 &",
            display,
            wayland,
            xdg_runtime,
            hyprland_sig,
            wallpaper_path_str,
            args_str
        );

        log::info!("Shell command: {}", shell_cmd);

        let mut cmd = Command::new("sh");
        cmd.args(["-c", &shell_cmd])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());

        let child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                log::error!("Failed to spawn shell command: {}", e);
                return Err(anyhow!("Failed to start wallpaper process: {}", e));
            }
        };

        let pid = child.id();
        log::info!("Shell process started with PID: {}", pid);

        *self.using_service.lock().unwrap() = false;
        *self.current_process.lock().unwrap() = Some(child);
        *self.current_pid.lock().unwrap() = Some(pid);  // Store PID separately for reliable killing
        *self.current_wallpaper.lock().unwrap() =
            Some(wallpaper_path.as_ref().to_string_lossy().to_string());
        *self.detected_pid.lock().unwrap() = None;  // Clear detected PID since we're managing this process

        Ok(())
    }

    /// Clean up any direct-spawned processes without touching service
    fn cleanup_direct_processes(&self) {
        // Reap current_process if we have one
        if let Some(mut child) = self.current_process.lock().unwrap().take() {
            log::info!("Reaping tracked direct process PID: {}", child.id());
            let _ = child.kill();
            let _ = child.wait();
        }

        // Clear direct process tracking
        *self.current_pid.lock().unwrap() = None;
        *self.current_process.lock().unwrap() = None;
    }

    /// Stop the current wallpaper - handles both service and direct modes
    pub fn stop_wallpaper(&self) -> Result<()> {
        log::info!("Stopping wallpaper...");

        // Stop service if it's running
        if SystemService::is_service_running() {
            log::info!("Stopping systemd service");
            if let Err(e) = SystemService::stop_service() {
                log::warn!("Failed to stop service: {}", e);
            }
        }

        // Clean up any direct-spawned processes
        if let Some(mut child) = self.current_process.lock().unwrap().take() {
            log::info!("Cleaning up tracked child process");
            let _ = child.kill();
            let _ = child.wait();
        }

        // Clear tracked PIDs
        *self.current_pid.lock().unwrap() = None;
        *self.detected_pid.lock().unwrap() = None;

        // Use pkill -f to catch any remaining processes (belt and suspenders)
        // Using -f for full command line match to catch wrapper scripts too
        log::info!("Running pkill to ensure all linux-wallpaperengine processes are stopped");

        // First SIGTERM for graceful shutdown
        let output = Command::new("pkill")
            .arg("-15")  // SIGTERM
            .arg("-f")   // Full command line match
            .arg("linux-wallpaperengine")
            .output();

        match output {
            Ok(result) => {
                if result.status.success() {
                    log::info!("Sent SIGTERM to linux-wallpaperengine processes");
                    std::thread::sleep(Duration::from_millis(500));

                    // Force kill any remaining
                    let _ = Command::new("pkill")
                        .arg("-9")
                        .arg("-f")
                        .arg("linux-wallpaperengine")
                        .output();
                } else {
                    log::debug!("No additional linux-wallpaperengine processes found to stop");
                }
            }
            Err(e) => {
                log::warn!("Failed to run pkill: {}", e);
            }
        }

        *self.current_wallpaper.lock().unwrap() = None;
        *self.using_service.lock().unwrap() = false;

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
            // Skip bash wrapper scripts - we want the actual binary
            if line.contains("/bin/bash") || line.contains("/bin/sh") {
                continue;
            }
            // Only detect desktop wallpapers (with --screen-root), not preview windows
            if !line.contains("--screen-root") {
                continue;
            }
            if line.contains("linux-wallpaperengine") {
                let parts: Vec<&str> = line.split_whitespace().collect();

                // First part is the PID
                if let Some(pid_str) = parts.first() {
                    if let Ok(pid) = pid_str.parse::<i32>() {
                        // Look for workshop path or ID in the command line arguments
                        // Skip PID (index 0) and binary name (index 1)
                        for (i, arg) in parts.iter().enumerate().skip(2) {
                            // Skip option flags themselves
                            if arg.starts_with('-') || arg.starts_with("--") {
                                continue;
                            }

                            // Check if previous arg was an option that takes a non-path value
                            // Note: --bg takes the wallpaper path, so we DON'T skip its value
                            if i > 0 {
                                let prev = parts.get(i - 1).unwrap_or(&"");
                                if *prev == "--screen-root" || *prev == "--fps" || *prev == "--volume"
                                    || *prev == "-r" || *prev == "-f" {
                                    continue;
                                }
                                // If previous was --bg or -b, this IS the wallpaper path - use it!
                                if *prev == "--bg" || *prev == "-b" {
                                    log::info!("Detected running wallpaper with PID {} from --bg arg: {}", pid, arg);
                                    *self.detected_pid.lock().unwrap() = Some(pid);
                                    *self.current_wallpaper.lock().unwrap() = Some(arg.to_string());
                                    return Ok(Some(arg.to_string()));
                                }
                            }

                            // Check if it's a workshop path (contains workshop/content)
                            if arg.contains("workshop/content") || arg.contains("workshop\\content") {
                                log::info!("Detected running wallpaper with PID {} at path: {}", pid, arg);
                                *self.detected_pid.lock().unwrap() = Some(pid);
                                *self.current_wallpaper.lock().unwrap() = Some(arg.to_string());
                                return Ok(Some(arg.to_string()));
                            }

                            // Check if it's a numeric workshop ID
                            if arg.parse::<u64>().is_ok() && arg.len() >= 6 {
                                log::info!("Detected running wallpaper with PID {} and workshop ID: {}", pid, arg);
                                *self.detected_pid.lock().unwrap() = Some(pid);
                                *self.current_wallpaper.lock().unwrap() = Some(arg.to_string());
                                return Ok(Some(arg.to_string()));
                            }

                            // Check if it's an existing path
                            if PathBuf::from(arg).exists() {
                                log::info!("Detected running wallpaper with PID {} at path: {}", pid, arg);
                                *self.detected_pid.lock().unwrap() = Some(pid);
                                *self.current_wallpaper.lock().unwrap() = Some(arg.to_string());
                                return Ok(Some(arg.to_string()));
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
    /// The preview is completely detached - we fire and forget
    pub fn start_preview<P: AsRef<Path>>(&self, wallpaper_path: P) -> Result<()> {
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

        // Fire and forget - completely detach the preview process using setsid
        // User can open multiple previews and close them manually
        let wallpaper_path_str = self.linux_wallpaperengine_path.to_string_lossy();

        // Quote args that might contain spaces (like paths)
        let args_str = args.iter()
            .map(|a| {
                if a.contains(' ') || a.contains('\'') || a.contains('"') {
                    format!("'{}'", a.replace('\'', "'\\''"))
                } else {
                    a.clone()
                }
            })
            .collect::<Vec<_>>()
            .join(" ");

        // Build environment export string for display variables
        let display = std::env::var("DISPLAY").unwrap_or_else(|_| ":0".to_string());
        let wayland = std::env::var("WAYLAND_DISPLAY").unwrap_or_else(|_| "wayland-1".to_string());
        let xdg_runtime = std::env::var("XDG_RUNTIME_DIR")
            .unwrap_or_else(|_| format!("/run/user/{}", get_current_uid()));
        let hyprland_sig = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").unwrap_or_default();

        // Use setsid to fully detach
        let shell_cmd = format!(
            "DISPLAY='{}' WAYLAND_DISPLAY='{}' XDG_RUNTIME_DIR='{}' HYPRLAND_INSTANCE_SIGNATURE='{}' setsid '{}' {} </dev/null &",
            display,
            wayland,
            xdg_runtime,
            hyprland_sig,
            wallpaper_path_str,
            args_str
        );

        log::info!("Preview shell command: {}", shell_cmd);

        let mut cmd = Command::new("sh");
        cmd.args(["-c", &shell_cmd])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());

        match cmd.spawn() {
            Ok(child) => {
                log::info!("Preview shell process started with PID: {}", child.id());
            }
            Err(e) => {
                log::error!("Failed to spawn preview command: {}", e);
                return Err(anyhow!("Failed to start preview process: {}", e));
            }
        }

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
    /// Stop preview is now a no-op since previews are fire-and-forget
    /// User closes preview windows manually
    pub fn stop_preview(&self) -> Result<()> {
        Ok(())
    }

    /// Preview tracking is no longer done - always returns false
    pub fn is_preview_running(&self) -> bool {
        false
    }
}

impl Default for WallpaperManager {
    fn default() -> Self {
        Self::new().expect("Failed to create WallpaperManager")
    }
}

impl Drop for WallpaperManager {
    fn drop(&mut self) {
        // Don't stop the wallpaper when the app closes - it should keep running
        // Only clean up our tracked Child handle to avoid zombie processes
        if let Some(mut child) = self.current_process.lock().unwrap().take() {
            // Forget about the child without killing it - let it run independently
            std::mem::forget(child);
        }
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
