use anyhow::{anyhow, Context, Result};
use nix::sys::signal::{kill, Signal};
use nix::unistd::Pid;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
use tokio::time::Duration;

use super::config::WallpaperConfig;
use super::manifest::{is_mural_wallpaper, MuralManifest, WallpaperType};
use super::mpv::MpvProcess;
use super::native_runtime::NativeRuntimeClient;
use super::process::RendererPid;
use super::{scene_harness, shader_harness};
use crate::system::{host_command, SystemService};

/// Which renderer should handle a given wallpaper directory.
#[derive(Debug, Clone, PartialEq)]
pub enum WallpaperKind {
    /// Steam Workshop wallpaper — rendered by linux-wallpaperengine.
    SteamWorkshop,
    /// Mural native web wallpaper (`type: "web"` in mural.json).
    /// Phase 1: falls through to linux-wallpaperengine (web type is compatible).
    MuralWeb,
    /// Mural native shader wallpaper (`type: "shader"` in mural.json).
    /// Phase 1: falls through to linux-wallpaperengine.
    MuralShader,
    /// Mural native video wallpaper (`type: "video"` in mural.json).
    MuralVideo,
    /// Mural Scene wallpaper — multi-layer composited via scene harness.
    /// Phase 1: rendered via mural-runtime or falls through to lwe with generated scene harness.
    MuralScene,
}

/// Detect what kind of wallpaper lives at `path`.
pub fn detect_wallpaper_kind(path: &Path) -> WallpaperKind {
    if !is_mural_wallpaper(path) {
        return WallpaperKind::SteamWorkshop;
    }
    match MuralManifest::load(path) {
        Ok(manifest) => match manifest.wallpaper_type {
            WallpaperType::Web => WallpaperKind::MuralWeb,
            WallpaperType::Shader => WallpaperKind::MuralShader,
            WallpaperType::Video => WallpaperKind::MuralVideo,
            WallpaperType::Scene => WallpaperKind::MuralScene,
        },
        Err(e) => {
            log::warn!(
                "Failed to parse mural.json, treating as SteamWorkshop: {}",
                e
            );
            WallpaperKind::SteamWorkshop
        }
    }
}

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

/// Send a signal to a process, returning an error if it no longer exists.
fn send_signal(pid: i32, signal: Signal) -> Result<()> {
    kill(Pid::from_raw(pid), signal).map_err(|e| anyhow!("Failed to send signal: {}", e))
}

/// How often a tracked wallpaper is re-checked when that costs no process
/// spawn (a socket connect, a `/proc` read or `try_wait`).
const LIVENESS_INTERVAL: Duration = Duration::from_secs(10);
/// How often a host PID is re-checked under Flatpak: each check spawns
/// `flatpak-spawn --host grep`.
const HOST_LIVENESS_INTERVAL: Duration = Duration::from_secs(30);
/// Detection retries right after a start/stop command, while a renderer the
/// service starts comes up.
const SETTLE_INTERVAL: Duration = Duration::from_secs(2);
const SETTLE_CHECKS: u32 = 5;
/// Detection interval when nothing is found: 30 s, 60 s, then 120 s.
const IDLE_DETECTION_INTERVAL: Duration = Duration::from_secs(30);
const IDLE_DETECTION_MAX_DOUBLINGS: u32 = 2;

/// When the background loop next looks for a running wallpaper. Full
/// detection spawns pgrep in the sandbox and on the host, so it runs at
/// startup, after start/stop commands, and with backoff while nothing runs.
#[derive(Debug, Default)]
struct DetectionSchedule {
    settle_checks: u32,
    misses: u32,
}

impl DetectionSchedule {
    /// A start/stop command: retry detection quickly a few times.
    fn on_request(&mut self) {
        self.settle_checks = SETTLE_CHECKS;
        self.misses = 0;
    }

    fn on_found(&mut self) {
        self.settle_checks = 0;
        self.misses = 0;
    }

    /// Nothing found: the delay before the next detection.
    fn on_miss(&mut self) -> Duration {
        if self.settle_checks > 0 {
            self.settle_checks -= 1;
            return SETTLE_INTERVAL;
        }
        let doublings = self.misses.min(IDLE_DETECTION_MAX_DOUBLINGS);
        self.misses += 1;
        IDLE_DETECTION_INTERVAL * 2u32.pow(doublings)
    }
}

/// Record `detected` as the latest detection result; true when it changed
/// (only then is it worth a log line).
fn detection_changed(last: &mut Option<String>, detected: Option<&str>) -> bool {
    if last.as_deref() == detected {
        return false;
    }
    *last = detected.map(str::to_string);
    true
}

/// Represents a compatibility warning from linux-wallpaperengine
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub struct WallpaperWarning {
    pub category: String,
    pub message: String,
}

pub struct WallpaperManager {
    current_process: Arc<Mutex<Option<Child>>>,
    current_pid: Arc<Mutex<Option<u32>>>, // PID of process we started (stored separately for reliable killing)
    current_wallpaper: Arc<Mutex<Option<String>>>,
    /// A renderer not held as a `Child`: one found by detection, or lwe started on
    /// the host under Flatpak (where the `Child` would only be `flatpak-spawn`).
    renderer_pid: Arc<Mutex<Option<RendererPid>>>,
    config: Arc<Mutex<WallpaperConfig>>,
    /// linux-wallpaperengine, if installed. Optional: Mural-native wallpapers
    /// (web/shader/scene/video) do not need it, only Workshop wallpapers do.
    linux_wallpaperengine_path: Option<PathBuf>,
    /// Warnings from the current wallpaper
    warnings: Arc<Mutex<HashSet<WallpaperWarning>>>,
    /// Whether wallpaper is currently managed by systemd service
    using_service: Arc<Mutex<bool>>,
    /// Running MPV process for video wallpapers
    mpv_process: Arc<Mutex<Option<MpvProcess>>>,
    /// Running mural-runtime client for web/shader wallpapers (Phase 2)
    native_runtime: Arc<Mutex<Option<NativeRuntimeClient>>>,
    /// Socket path of an externally-detected mural-runtime (e.g. started by systemd).
    /// Used to push audio to wallpapers that outlive the app window.
    detected_socket: Arc<Mutex<Option<PathBuf>>>,
    /// PID of a running preview process (mural-runtime --preview or lwe windowed)
    preview_pid: Arc<Mutex<Option<u32>>>,
    /// Whether the wallpaper is currently paused (SIGSTOP'd).
    paused: Arc<AtomicBool>,
    /// Background detection schedule (see `refresh_wallpaper_state`).
    detection: Mutex<DetectionSchedule>,
    /// Wakes the background detection loop early (see `request_detection`).
    detection_wake: Arc<tokio::sync::Notify>,
    /// The wallpaper the last detection found, so detections are logged only on change.
    last_detected: Mutex<Option<String>>,
}

impl WallpaperManager {
    pub fn new() -> Result<Self> {
        let linux_wallpaperengine_path = match Self::find_linux_wallpaperengine() {
            Ok(p) => Some(p),
            Err(e) => {
                log::warn!("{e} Workshop wallpapers will not play until it is installed.");
                None
            }
        };

        // Check if service is currently running (e.g., on app startup after login)
        let service_running = SystemService::is_service_running();

        Ok(Self {
            current_process: Arc::new(Mutex::new(None)),
            current_pid: Arc::new(Mutex::new(None)),
            current_wallpaper: Arc::new(Mutex::new(None)),
            renderer_pid: Arc::new(Mutex::new(None)),
            config: Arc::new(Mutex::new(WallpaperConfig::load())),
            linux_wallpaperengine_path,
            warnings: Arc::new(Mutex::new(HashSet::new())),
            using_service: Arc::new(Mutex::new(service_running)),
            mpv_process: Arc::new(Mutex::new(None)),
            native_runtime: Arc::new(Mutex::new(None)),
            detected_socket: Arc::new(Mutex::new(None)),
            preview_pid: Arc::new(Mutex::new(None)),
            paused: Arc::new(AtomicBool::new(false)),
            detection: Mutex::new(DetectionSchedule::default()),
            detection_wake: Arc::new(tokio::sync::Notify::new()),
            last_detected: Mutex::new(None),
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

        // Try to find in the (host) PATH
        if let Some(path) = host_command::which("linux-wallpaperengine") {
            log::info!("Found linux-wallpaperengine in PATH: {:?}", path);
            return Ok(path);
        }

        Err(anyhow!(
            "linux-wallpaperengine not found. Please install it first."
        ))
    }

    /// Stop the running mural-runtime client (if any) via IPC stop command.
    fn stop_native_runtime(&self) {
        if let Some(client) = self.native_runtime.lock().unwrap().take() {
            client.stop();
        }
    }

    /// Quit the tracked MPV and any other Mural mpv still answering on a socket
    /// (e.g. one started before an app restart), so none keeps decoding.
    fn kill_mpv(&self) {
        if let Some(proc) = self.mpv_process.lock().unwrap().take() {
            proc.quit();
        }
        for proc in MpvProcess::all_running() {
            proc.quit();
        }
    }

    /// Kill only renderer processes this manager spawned or explicitly detected.
    fn kill_all_wallpaper_processes(&self) -> Result<()> {
        if let Some(mut child) = self.current_process.lock().unwrap().take() {
            log::info!("Stopping tracked wallpaper process PID: {}", child.id());
            let _ = child.kill();
            let _ = child.wait();
        }

        if let Some(pid) = self.renderer_pid.lock().unwrap().take() {
            // Detection intentionally permits externally launched lwe instances, but only by
            // their verified PID (never by a system-wide name match).
            pid.terminate("linux-wallpaperengine", Duration::from_millis(200));
        }

        *self.current_pid.lock().unwrap() = None;
        *self.current_wallpaper.lock().unwrap() = None;
        Ok(())
    }

    /// Start a wallpaper. Detects the wallpaper kind and routes to the appropriate renderer.
    ///
    /// Phase 1 routing:
    /// - SteamWorkshop / MuralWeb / MuralShader → linux-wallpaperengine (service or direct)
    /// - MuralVideo → returns an unsupported error until the MPV renderer is implemented
    pub fn start_wallpaper<P: AsRef<Path>>(&self, wallpaper_path: P) -> Result<()> {
        // Clear previous warnings
        self.warnings.lock().unwrap().clear();

        // Always stop any running mural-runtime and mpv before starting anything new.
        // Without this, switching from a Mural wallpaper to lwe/video leaves a zombie,
        // and switching away from a video leaves mpv decoding.
        self.stop_native_runtime();
        self.kill_mpv();

        let kind = detect_wallpaper_kind(wallpaper_path.as_ref());
        log::info!("Starting wallpaper, detected kind: {:?}", kind);

        match kind {
            WallpaperKind::MuralVideo => {
                // Kill any running lwe first (MPV was stopped above).
                self.kill_all_wallpaper_processes()?;

                let manifest = MuralManifest::load(wallpaper_path.as_ref())
                    .context("Failed to read mural.json for video wallpaper")?;
                let monitor = self.config.lock().unwrap().monitor.clone();

                match MpvProcess::spawn(&manifest, wallpaper_path.as_ref(), monitor.as_deref()) {
                    Ok(proc) => {
                        *self.mpv_process.lock().unwrap() = Some(proc);
                        *self.current_wallpaper.lock().unwrap() =
                            Some(wallpaper_path.as_ref().to_string_lossy().to_string());
                        *self.using_service.lock().unwrap() = false;
                        log::info!("Video wallpaper started via MPV");
                    }
                    Err(e) => {
                        return Err(e.context("Failed to start video wallpaper"));
                    }
                }
                return Ok(());
            }
            WallpaperKind::MuralShader | WallpaperKind::MuralWeb | WallpaperKind::MuralScene => {
                let config = self.config.lock().unwrap();
                let monitor = config.monitor.clone();
                drop(config);

                // Always regenerate harness files before spawning so both mural-runtime
                // and the lwe fallback path find an up-to-date harness.
                match MuralManifest::load(wallpaper_path.as_ref()) {
                    Ok(manifest) => {
                        let result = if kind == WallpaperKind::MuralShader {
                            shader_harness::prepare_shader_wallpaper(
                                &manifest,
                                wallpaper_path.as_ref(),
                            )
                        } else if kind == WallpaperKind::MuralScene {
                            scene_harness::prepare_scene_wallpaper(
                                &manifest,
                                wallpaper_path.as_ref(),
                            )
                        } else {
                            shader_harness::prepare_web_wallpaper(
                                &manifest,
                                wallpaper_path.as_ref(),
                            )
                        };
                        if let Err(e) = result {
                            log::warn!("[harness] Failed to prepare: {}", e);
                        }
                    }
                    Err(e) => log::warn!("[harness] Could not read mural.json: {}", e),
                }

                // Kill any previous native runtime before starting a new one.
                self.stop_native_runtime();

                // In the Flatpak the runtime must start outside this sandbox:
                // spawned here it gets no wlr-layer-shell (an ordinary window)
                // and dies with the app. The autostart service launches it
                // properly, so use it whenever it is installed.
                if host_command::is_flatpak() && SystemService::get_service_status().installed {
                    return self.start_via_service(&wallpaper_path);
                }

                match NativeRuntimeClient::spawn(wallpaper_path.as_ref(), monitor.as_deref()) {
                    Ok(client) => {
                        log::info!("[native-runtime] Using mural-runtime for {:?}", kind);
                        *self.native_runtime.lock().unwrap() = Some(client);
                        *self.current_wallpaper.lock().unwrap() =
                            Some(wallpaper_path.as_ref().to_string_lossy().to_string());
                        *self.using_service.lock().unwrap() = false;
                        return Ok(());
                    }
                    Err(e) => {
                        log::info!(
                            "[native-runtime] Not available ({}), falling back to lwe",
                            e
                        );
                    }
                }
                // Harness already written above — fall through to lwe path.
            }
            WallpaperKind::SteamWorkshop => {
                // Already has project.json — nothing to prepare.
            }
        }

        // Check if systemd service is installed
        let service_status = SystemService::get_service_status();

        if service_status.installed {
            self.start_via_service(&wallpaper_path)
        } else {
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
        SystemService::start_service().context("Failed to start systemd service")?;

        // Update our tracking state
        *self.using_service.lock().unwrap() = true;
        *self.current_wallpaper.lock().unwrap() =
            Some(wallpaper_path.as_ref().to_string_lossy().to_string());
        *self.current_process.lock().unwrap() = None;
        *self.current_pid.lock().unwrap() = None;
        *self.renderer_pid.lock().unwrap() = None;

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

        // Under Flatpak a retained Child would be flatpak-spawn, not lwe: SIGSTOP
        // froze flatpak-spawn and lwe kept rendering. Start lwe detached on the
        // host and track its host PID, which is checked and signalled on the host.
        if host_command::is_flatpak() {
            let lwe = self.lwe_path()?.to_string_lossy().into_owned();
            let pid = match self.lwe_cef_preload(wallpaper_path.as_ref()) {
                Some(cef) => {
                    let argv: Vec<String> = [format!("LD_PRELOAD={cef}"), lwe]
                        .into_iter()
                        .chain(args)
                        .collect();
                    host_command::spawn_detached("env", &argv)
                }
                None => host_command::spawn_detached(&lwe, &args),
            }
            .context("Failed to start wallpaper process")?;
            log::info!("Wallpaper process started on the host with PID: {}", pid);
            *self.using_service.lock().unwrap() = false;
            *self.renderer_pid.lock().unwrap() = Some(RendererPid::of_host_command(pid as i32));
            *self.current_wallpaper.lock().unwrap() =
                Some(wallpaper_path.as_ref().to_string_lossy().to_string());
            return Ok(());
        }

        // `setsid` execs the renderer, so the retained Child is the actual lwe process.
        // Keeping it lets stop/restart wait and reap it instead of leaking zombies.
        let display = std::env::var("DISPLAY").unwrap_or_else(|_| ":0".to_string());
        let wayland = std::env::var("WAYLAND_DISPLAY").unwrap_or_else(|_| "wayland-1".to_string());
        let xdg_runtime = std::env::var("XDG_RUNTIME_DIR")
            .unwrap_or_else(|_| format!("/run/user/{}", get_current_uid()));
        let hyprland_sig = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").unwrap_or_default();

        let mut cmd = host_command::command("setsid");
        // `env` (exec'd by setsid, then exec'ing lwe) keeps the PID and works
        // through flatpak-spawn, where Command::env would not reach the host.
        if let Some(cef) = self.lwe_cef_preload(wallpaper_path.as_ref()) {
            cmd.arg("env").arg(format!("LD_PRELOAD={cef}"));
        }
        cmd.arg(self.lwe_path()?)
            .args(&args)
            .env("DISPLAY", display)
            .env("WAYLAND_DISPLAY", wayland)
            .env("XDG_RUNTIME_DIR", xdg_runtime)
            .env("HYPRLAND_INSTANCE_SIGNATURE", hyprland_sig)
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
        log::info!("Wallpaper process started with PID: {}", pid);

        *self.using_service.lock().unwrap() = false;
        *self.current_process.lock().unwrap() = Some(child);
        *self.current_pid.lock().unwrap() = Some(pid); // Store PID separately for reliable killing
        *self.current_wallpaper.lock().unwrap() =
            Some(wallpaper_path.as_ref().to_string_lossy().to_string());
        *self.renderer_pid.lock().unwrap() = None; // Clear detected PID since we're managing this process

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

    /// Stop the current wallpaper - handles service, direct lwe, and MPV modes
    pub fn stop_wallpaper(&self) -> Result<()> {
        log::info!("Stopping wallpaper...");

        // Stop native runtime if it's running.
        self.stop_native_runtime();

        // Stop MPV if it's running.
        self.kill_mpv();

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

        // A detected renderer may be externally launched. Preserve that support, but
        // signal only its verified PID so another Mural instance is never affected.
        if let Some(pid) = self.renderer_pid.lock().unwrap().take() {
            let expected = if pid.matches("mural-runtime") {
                "mural-runtime"
            } else {
                "linux-wallpaperengine"
            };
            pid.terminate(expected, Duration::from_millis(500));
        }
        *self.current_pid.lock().unwrap() = None;
        *self.detected_socket.lock().unwrap() = None;

        *self.current_wallpaper.lock().unwrap() = None;
        *self.using_service.lock().unwrap() = false;

        Ok(())
    }

    /// Get the PID of the current wallpaper process (either managed or detected).
    fn get_wallpaper_pid(&self) -> Option<RendererPid> {
        // First check our managed process
        if let Some(pid) = *self.current_pid.lock().unwrap() {
            return Some(RendererPid::local(pid as i32));
        }

        // Fallback to Child handle
        if let Some(ref child) = *self.current_process.lock().unwrap() {
            return Some(RendererPid::local(child.id() as i32));
        }

        // A detected or host-started renderer
        *self.renderer_pid.lock().unwrap()
    }

    /// Send a signal to the current wallpaper process (on the host for a host PID).
    fn send_signal_to_wallpaper(&self, signal: Signal, action: &str) -> Result<()> {
        if let Some(pid) = self.get_wallpaper_pid() {
            log::info!("{} wallpaper process with PID: {:?}", action, pid);
            pid.signal("linux-wallpaperengine", signal)
                .context(format!("Failed to {} wallpaper", action.to_lowercase()))?;
        }
        Ok(())
    }

    /// Pause the current wallpaper (native runtime, MPV, or lwe).
    pub fn pause_wallpaper(&self) -> Result<()> {
        // Pause native runtime child if active.
        {
            let guard = self.native_runtime.lock().unwrap();
            if let Some(ref client) = *guard {
                // The runtime's own pause, over its socket: not SIGSTOP, which
                // would freeze its tray icon too, and not a signal to the PID
                // file's pid, which under Flatpak is another sandbox's.
                log::info!("Pausing native runtime");
                let result = client.set_paused(true).context("Failed to pause native runtime");
                if result.is_ok() {
                    self.paused.store(true, Ordering::Relaxed);
                }
                return result;
            }
        }
        // Pause MPV if it's the active renderer.
        if let Some(ref proc) = *self.mpv_process.lock().unwrap() {
            log::info!("Pausing MPV at {}", proc.socket_path().display());
            let result = proc.set_paused(true).context("Failed to pause MPV");
            if result.is_ok() {
                self.paused.store(true, Ordering::Relaxed);
            }
            return result;
        }
        let result = self.send_signal_to_wallpaper(Signal::SIGSTOP, "Pausing");
        if result.is_ok() {
            self.paused.store(true, Ordering::Relaxed);
        }
        result
    }

    /// Resume the current wallpaper (native runtime, MPV, or lwe).
    pub fn resume_wallpaper(&self) -> Result<()> {
        // Resume native runtime child if active.
        {
            let guard = self.native_runtime.lock().unwrap();
            if let Some(ref client) = *guard {
                log::info!("Resuming native runtime");
                let result = client.set_paused(false).context("Failed to resume native runtime");
                if result.is_ok() {
                    self.paused.store(false, Ordering::Relaxed);
                }
                return result;
            }
        }
        // Resume MPV if it's the active renderer.
        if let Some(ref proc) = *self.mpv_process.lock().unwrap() {
            log::info!("Resuming MPV at {}", proc.socket_path().display());
            let result = proc.set_paused(false).context("Failed to resume MPV");
            if result.is_ok() {
                self.paused.store(false, Ordering::Relaxed);
            }
            return result;
        }
        let result = self.send_signal_to_wallpaper(Signal::SIGCONT, "Resuming");
        if result.is_ok() {
            self.paused.store(false, Ordering::Relaxed);
        }
        result
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Relaxed)
    }

    /// Clear all wallpaper-related state.
    fn clear_wallpaper_state(&self) {
        *self.current_pid.lock().unwrap() = None;
        *self.current_process.lock().unwrap() = None;
        *self.current_wallpaper.lock().unwrap() = None;
        *self.renderer_pid.lock().unwrap() = None;
    }

    /// Check if a wallpaper is currently running (lwe or MPV).
    pub fn is_running(&self) -> bool {
        // Check native runtime first.
        {
            let rt_guard = self.native_runtime.lock().unwrap();
            if let Some(ref client) = *rt_guard {
                if client.is_alive() {
                    return true;
                }
                log::info!("[native-runtime] Socket gone — runtime has exited");
                drop(rt_guard);
                *self.native_runtime.lock().unwrap() = None;
                *self.current_wallpaper.lock().unwrap() = None;
            }
        }

        // Check MPV: alive while its IPC socket answers.
        {
            let mpv_guard = self.mpv_process.lock().unwrap();
            if let Some(ref proc) = *mpv_guard {
                if proc.is_alive() {
                    return true;
                }
                log::info!("[mpv] Socket gone — mpv has exited");
                drop(mpv_guard);
                *self.mpv_process.lock().unwrap() = None;
                *self.current_wallpaper.lock().unwrap() = None;
            }
        }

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

        // Check for a detected or host-started renderer. The sandbox cannot see a
        // host PID, and checking it on the host spawns a process, so a host PID
        // counts as running here; the background detection loop re-checks it.
        if let Some(pid) = *self.renderer_pid.lock().unwrap() {
            if pid.on_host || is_process_alive(pid.pid) {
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

    /// Return true if a mural-runtime instance is managing the current wallpaper.
    pub fn is_using_native_runtime(&self) -> bool {
        self.native_runtime.lock().unwrap().is_some()
    }

    /// Return the Unix socket path of the active mural-runtime, if any.
    ///
    /// The socket lives at a fixed, predictable path so the app can reconnect
    /// after restarts without needing to track a child PID.
    pub fn native_runtime_socket_path(&self) -> Option<std::path::PathBuf> {
        // Owned client (we spawned this session)
        if let Some(path) = self
            .native_runtime
            .lock()
            .unwrap()
            .as_ref()
            .map(|c| c.socket_path().to_path_buf())
        {
            return Some(path);
        }
        // No owned client — check whether the fixed socket file exists (runtime
        // started by systemd or a previous app session that exited cleanly).
        let sock = super::native_runtime::runtime_socket_path();
        if sock.exists() {
            return Some(sock);
        }
        None
    }

    /// Return true if any mural-runtime is reachable (owned or externally detected).
    pub fn has_mural_runtime(&self) -> bool {
        self.native_runtime_socket_path().is_some()
    }

    /// Push a property value to the running mural-runtime (no-op if not active).
    ///
    /// The new value is also persisted to `mural.json` so it survives restarts.
    pub async fn set_wallpaper_property(
        &self,
        name: &str,
        value: &serde_json::Value,
    ) -> Result<()> {
        // Persist to mural.json AND regenerate the on-disk harness so that if the
        // WebView ever reloads (web process crash recovery, explicit reload) it picks
        // up the user's current value rather than the old baked-in default.
        if let Some(wallpaper_path) = self.get_current_wallpaper() {
            let dir = Path::new(&wallpaper_path);
            match MuralManifest::load(dir) {
                Ok(mut manifest) => {
                    manifest.update_property_default(name, value);
                    if let Err(e) = manifest.save(dir) {
                        log::warn!(
                            "[manager] Failed to persist property '{}' to mural.json: {}",
                            name,
                            e
                        );
                    } else {
                        // Regenerate the harness from the updated manifest so the disk
                        // file stays in sync without requiring a full wallpaper restart.
                        let regen: Result<()> = match manifest.wallpaper_type {
                            WallpaperType::Shader => {
                                shader_harness::prepare_shader_wallpaper(&manifest, dir).map(|_| ())
                            }
                            WallpaperType::Web => {
                                shader_harness::prepare_web_wallpaper(&manifest, dir).map(|_| ())
                            }
                            WallpaperType::Scene => {
                                scene_harness::prepare_scene_wallpaper(&manifest, dir).map(|_| ())
                            }
                            WallpaperType::Video => Ok(()), // no harness for video
                        };
                        if let Err(e) = regen {
                            log::warn!(
                                "[manager] Failed to regenerate harness for property '{}': {}",
                                name,
                                e
                            );
                        }
                    }
                }
                Err(e) => {
                    log::warn!(
                        "[manager] Could not load mural.json to persist property '{}': {}",
                        name,
                        e
                    );
                }
            }
        }

        let socket_path = {
            let guard = self.native_runtime.lock().unwrap();
            guard.as_ref().map(|c| c.socket_path().to_path_buf())
        };
        if let Some(path) = socket_path {
            super::native_runtime::send_command(
                &path,
                &super::native_runtime::set_property_json(name, value),
            )
            .await
            .map(|_| ())
            .context("Failed to set wallpaper property")
        } else {
            Ok(()) // lwe mode: properties not pushable at runtime
        }
    }

    /// Reload the wallpaper in the running mural-runtime (no-op if not active).
    pub async fn reload_wallpaper(&self) -> Result<()> {
        let socket_path = {
            let guard = self.native_runtime.lock().unwrap();
            guard.as_ref().map(|c| c.socket_path().to_path_buf())
        };
        if let Some(path) = socket_path {
            super::native_runtime::send_command(&path, super::native_runtime::CMD_RELOAD)
                .await
                .map(|_| ())
                .context("Failed to reload wallpaper")
        } else {
            Ok(())
        }
    }

    /// One pass of the background wallpaper check, returning the delay until
    /// the next. A tracked wallpaper is only checked for liveness (no spawn,
    /// except one host `grep` for a Flatpak host PID); full detection runs only
    /// when nothing is tracked, on the schedule of [`DetectionSchedule`].
    pub fn refresh_wallpaper_state(&self) -> Duration {
        let host_pid = (*self.renderer_pid.lock().unwrap()).filter(|p| p.on_host);
        if self.is_running() {
            match host_pid {
                None => return self.detection_found(),
                Some(pid) if pid.matches("linux-wallpaperengine") => return self.detection_found(),
                Some(pid) => {
                    log::warn!("Wallpaper process (host PID {}) has exited", pid.pid);
                    self.clear_wallpaper_state();
                }
            }
        }

        match self.detect_running_wallpaper() {
            Ok(Some(_)) => self.detection_found(),
            Ok(None) => self.detection.lock().unwrap().on_miss(),
            Err(e) => {
                log::warn!("Wallpaper detection failed: {e}");
                self.detection.lock().unwrap().on_miss()
            }
        }
    }

    /// Something is tracked: reset the schedule and pick the liveness interval.
    fn detection_found(&self) -> Duration {
        self.detection.lock().unwrap().on_found();
        let on_host = (*self.renderer_pid.lock().unwrap()).is_some_and(|p| p.on_host);
        if on_host {
            HOST_LIVENESS_INTERVAL
        } else {
            LIVENESS_INTERVAL
        }
    }

    /// Run detection soon and retry it briefly (after a start or stop command).
    pub fn request_detection(&self) {
        self.detection.lock().unwrap().on_request();
        self.detection_wake.notify_one();
    }

    /// Notified by [`Self::request_detection`]; the background loop waits on it.
    pub fn detection_wake(&self) -> Arc<tokio::sync::Notify> {
        Arc::clone(&self.detection_wake)
    }

    fn record_detection(&self, path: &str, how: String) {
        if detection_changed(&mut self.last_detected.lock().unwrap(), Some(path)) {
            log::info!("Detected running wallpaper ({how}): {path}");
        }
    }

    fn record_no_detection(&self) {
        if detection_changed(&mut self.last_detected.lock().unwrap(), None) {
            log::info!("No running wallpaper detected");
        }
    }

    /// Detect if linux-wallpaperengine is already running and get the wallpaper info
    pub fn detect_running_wallpaper(&self) -> Result<Option<String>> {
        // A runtime answering on the shared socket: under Flatpak it lives in
        // another sandbox, invisible to pgrep here. It shows the wallpaper
        // last saved for the service.
        if let Some(client) = NativeRuntimeClient::connect().filter(|c| c.is_alive()) {
            if let Some(path) = SystemService::get_saved_wallpaper().ok().flatten() {
                self.record_detection(
                    &path,
                    format!("mural-runtime at {}", client.socket_path().display()),
                );
                *self.detected_socket.lock().unwrap() = Some(client.socket_path().to_path_buf());
                *self.native_runtime.lock().unwrap() = Some(client);
                *self.current_wallpaper.lock().unwrap() = Some(path.clone());
                *self.using_service.lock().unwrap() = SystemService::is_service_running();
                return Ok(Some(path));
            }
        }

        // A Mural mpv answering on its socket (video wallpaper), also one started
        // before this app session.
        if let Some(proc) = MpvProcess::find_running() {
            if let Some(dir) = proc.wallpaper_dir() {
                let path = dir.to_string_lossy().into_owned();
                self.record_detection(&path, format!("mpv at {}", proc.socket_path().display()));
                *self.mpv_process.lock().unwrap() = Some(proc);
                *self.current_wallpaper.lock().unwrap() = Some(path.clone());
                *self.using_service.lock().unwrap() = false;
                return Ok(Some(path));
            }
        }

        // Check for a running mural-runtime process first.
        // Command line: mural-runtime <wallpaper_dir> [--monitor N]
        // mural-runtime is bundled with the app, so look in our own (sandbox) PID namespace.
        let mr_output = Command::new("pgrep").args(["-a", "mural-runtime"]).output();
        if let Ok(out) = mr_output {
            if out.status.success() {
                let stdout = String::from_utf8_lossy(&out.stdout);
                // A `--preview` window is not the desktop wallpaper.
                for line in stdout.lines().filter(|l| !l.contains("--preview")) {
                    let parts: Vec<&str> = line.split_whitespace().collect();
                    // parts: [pid, /path/to/mural-runtime, wallpaper_dir, ...]
                    if parts.len() >= 3 {
                        let wallpaper_dir = parts[2];
                        if !wallpaper_dir.starts_with('-') && PathBuf::from(wallpaper_dir).exists()
                        {
                            if let Ok(pid) = parts[0].parse::<i32>() {
                                self.record_detection(
                                    wallpaper_dir,
                                    format!("mural-runtime PID {pid}"),
                                );
                                *self.renderer_pid.lock().unwrap() = Some(RendererPid::local(pid));
                                *self.current_wallpaper.lock().unwrap() =
                                    Some(wallpaper_dir.to_string());

                                // Reconstruct the socket path from PID so the audio
                                // push loop can reach this externally-started runtime.
                                let xdg = std::env::var("XDG_RUNTIME_DIR")
                                    .unwrap_or_else(|_| "/run/user/1000".to_string());
                                let sock = PathBuf::from(xdg).join(format!("mural-{}.sock", pid));
                                if sock.exists() {
                                    log::debug!("[detect] found socket: {}", sock.display());
                                    *self.detected_socket.lock().unwrap() = Some(sock);
                                } else {
                                    *self.detected_socket.lock().unwrap() = None;
                                }

                                return Ok(Some(wallpaper_dir.to_string()));
                            }
                        }
                    }
                }
            }
        }

        // Use pgrep to find linux-wallpaperengine processes
        let output = host_command::command("pgrep")
            .arg("-a") // Show full command line
            .arg("linux-wallpaper")
            .output()
            .context("Failed to run pgrep")?;

        if !output.status.success() {
            // No process found, clear detected PID
            *self.renderer_pid.lock().unwrap() = None;
            self.record_no_detection();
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
                        // A host PID under Flatpak (host pgrep).
                        let lwe_pid = RendererPid::of_host_command(pid);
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
                                if *prev == "--screen-root"
                                    || *prev == "--fps"
                                    || *prev == "--volume"
                                    || *prev == "-r"
                                    || *prev == "-f"
                                {
                                    continue;
                                }
                                // If previous was --bg or -b, this IS the wallpaper path - use it!
                                if *prev == "--bg" || *prev == "-b" {
                                    self.record_detection(arg, format!("lwe PID {pid}, --bg"));
                                    *self.renderer_pid.lock().unwrap() = Some(lwe_pid);
                                    *self.current_wallpaper.lock().unwrap() = Some(arg.to_string());
                                    return Ok(Some(arg.to_string()));
                                }
                            }

                            // Check if it's a workshop path (contains workshop/content)
                            if arg.contains("workshop/content") || arg.contains("workshop\\content")
                            {
                                self.record_detection(arg, format!("lwe PID {pid}"));
                                *self.renderer_pid.lock().unwrap() = Some(lwe_pid);
                                *self.current_wallpaper.lock().unwrap() = Some(arg.to_string());
                                return Ok(Some(arg.to_string()));
                            }

                            // Check if it's a numeric workshop ID
                            if arg.parse::<u64>().is_ok() && arg.len() >= 6 {
                                self.record_detection(arg, format!("lwe PID {pid}"));
                                *self.renderer_pid.lock().unwrap() = Some(lwe_pid);
                                *self.current_wallpaper.lock().unwrap() = Some(arg.to_string());
                                return Ok(Some(arg.to_string()));
                            }

                            // Check if it's an existing path
                            if PathBuf::from(arg).exists() {
                                self.record_detection(arg, format!("lwe PID {pid}"));
                                *self.renderer_pid.lock().unwrap() = Some(lwe_pid);
                                *self.current_wallpaper.lock().unwrap() = Some(arg.to_string());
                                return Ok(Some(arg.to_string()));
                            }
                        }
                    }
                }
            }
        }

        // No valid wallpaper found, clear detected PID
        *self.renderer_pid.lock().unwrap() = None;
        self.record_no_detection();
        Ok(None)
    }

    /// Update configuration and restart wallpaper if running
    pub fn update_config(&self, config: WallpaperConfig) -> Result<bool> {
        *self.config.lock().unwrap() = config;

        // If a wallpaper is running, restart it with the new config
        if self.is_running() {
            if let Some(wallpaper_path) = self.get_current_wallpaper() {
                log::info!(
                    "Restarting wallpaper with updated config: {}",
                    wallpaper_path
                );
                self.start_wallpaper(&wallpaper_path)?;
                return Ok(true); // Wallpaper was restarted
            }
        }

        Ok(false) // No wallpaper was running
    }

    /// Get current configuration
    pub fn get_config(&self) -> WallpaperConfig {
        self.config.lock().unwrap().clone()
    }

    /// Persist audio capture preference without restarting the wallpaper.
    pub fn set_capture_audio(&self, enabled: bool, device: Option<String>) {
        let mut config = self.config.lock().unwrap();
        config.capture_audio = enabled;
        config.capture_device = device;
        if let Err(e) = config.save() {
            log::error!("Failed to save audio capture config: {}", e);
        }
    }

    /// Get the path to linux-wallpaperengine binary
    /// Falls back to the bare name (resolved on `PATH` when the wrapper runs).
    pub fn get_linux_wallpaperengine_path(&self) -> String {
        self.lwe_path()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| "linux-wallpaperengine".to_string())
    }

    /// `libcef.so` to preload for linux-wallpaperengine when `wallpaper` is a
    /// Wallpaper Engine "web" project. lwe's bundled CEF aborts at startup
    /// with "close symbol missing" otherwise (seen with linux-wallpaperengine-git
    /// r643: every web wallpaper failed; with the preload they render).
    /// `MURAL_LWE_CEF_PRELOAD` overrides the lookup; set it empty to disable.
    pub(crate) fn lwe_cef_preload(&self, wallpaper: &Path) -> Option<String> {
        if !is_workshop_web_project(wallpaper) {
            return None;
        }
        if let Ok(v) = std::env::var("MURAL_LWE_CEF_PRELOAD") {
            return (!v.is_empty()).then_some(v);
        }
        let lwe = self.lwe_path().ok()?;
        let beside = std::fs::canonicalize(&lwe)
            .unwrap_or(lwe)
            .with_file_name("libcef.so");
        std::iter::once(beside.to_string_lossy().into_owned())
            .chain(LWE_CEF_CANDIDATES.iter().map(|s| s.to_string()))
            .find(|c| host_file_exists(c))
    }

    /// linux-wallpaperengine's path, looked up again if it was missing at
    /// startup (so installing it does not require restarting Mural).
    fn lwe_path(&self) -> Result<PathBuf> {
        match &self.linux_wallpaperengine_path {
            Some(p) => Ok(p.clone()),
            None => Self::find_linux_wallpaperengine(),
        }
    }

    /// Start a preview window for a wallpaper.
    ///
    /// - MuralShader → generate harness if needed, then mural-runtime --preview
    /// - MuralWeb    → mural-runtime --preview
    /// - MuralVideo  → MPV in a 1280×720 window
    /// - SteamWorkshop → lwe --window
    pub fn start_preview<P: AsRef<Path>>(&self, wallpaper_path: P) -> Result<()> {
        let path = wallpaper_path.as_ref();
        let kind = detect_wallpaper_kind(path);

        match kind {
            WallpaperKind::MuralShader => {
                // Regenerate the WebGL harness on every preview: one left by an
                // older Mural, or from before the shader was edited, is stale.
                match MuralManifest::load(path) {
                    Ok(manifest) => {
                        if let Err(e) = shader_harness::prepare_shader_wallpaper(&manifest, path) {
                            return Err(e.context("Failed to generate shader harness for preview"));
                        }
                    }
                    Err(e) => return Err(e.context("Failed to read mural.json")),
                }
                return self.start_mural_preview(path);
            }
            WallpaperKind::MuralScene => {
                // Regenerate the scene harness on every preview to pick up layer changes.
                match MuralManifest::load(path) {
                    Ok(manifest) => {
                        if let Err(e) = scene_harness::prepare_scene_wallpaper(&manifest, path) {
                            return Err(e.context("Failed to generate scene harness for preview"));
                        }
                    }
                    Err(e) => return Err(e.context("Failed to read mural.json")),
                }
                return self.start_mural_preview(path);
            }
            WallpaperKind::MuralWeb => {
                return self.start_mural_preview(path);
            }
            WallpaperKind::MuralVideo => {
                return self.start_video_preview(path);
            }
            WallpaperKind::SteamWorkshop => {}
        }

        // Fallback: lwe windowed preview for Steam workshop wallpapers.
        let config = self.config.lock().unwrap();
        let fps = config.fps;
        drop(config);

        let lwe = self.lwe_path()?.to_string_lossy().into_owned();
        let mut args = vec![
            "--window".to_string(),
            "1280x720".to_string(),
            "--bg".to_string(),
            path.to_string_lossy().to_string(),
            "--fps".to_string(),
            fps.to_string(),
            "--silent".to_string(),
        ];

        match self.lwe_cef_preload(path) {
            Some(cef) => {
                args.splice(0..0, [format!("LD_PRELOAD={cef}"), lwe]);
                self.spawn_detached("env", &args, "lwe-preview")
            }
            None => self.spawn_detached(&lwe, &args, "lwe-preview"),
        }
    }

    /// Spawn MPV in a normal 1280×720 window for video preview.
    fn start_video_preview(&self, wallpaper_path: &Path) -> Result<()> {
        let manifest = MuralManifest::load(wallpaper_path).context("Failed to read mural.json")?;
        let video_path = manifest.entry_path(wallpaper_path);
        if !video_path.exists() {
            return Err(anyhow!(
                "Video file not found: '{}'. Add a video file to the wallpaper directory.",
                video_path.display()
            ));
        }

        let mut args = vec![
            "--no-osc".to_string(),
            "--no-input-default-bindings".to_string(),
            "--geometry=1280x720".to_string(),
            format!("--title=Mural Preview — {}", manifest.title),
        ];
        if manifest.muted {
            args.push("--mute=yes".to_string());
        }
        if manifest.loop_video {
            args.push("--loop-file=inf".to_string());
        }
        args.push(video_path.to_string_lossy().to_string());

        let mut child = host_command::command("mpv")
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .context("Failed to spawn MPV preview")?;

        let pid = child.id();
        *self.preview_pid.lock().unwrap() = Some(pid);
        log::info!("[preview] MPV preview started (PID {})", pid);
        std::thread::spawn(move || {
            let _ = child.wait();
        });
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

    /// Spawn mural-runtime in `--preview` mode (floating window, no layer-shell).
    /// Keeps the PID so `is_preview_running` can report accurately.
    fn start_mural_preview(&self, wallpaper_path: &Path) -> Result<()> {
        let binary =
            super::native_runtime::find_mural_runtime().context("mural-runtime not found")?;

        // Kill any existing preview first.
        if let Some(pid) = self.preview_pid.lock().unwrap().take() {
            let _ = send_signal(pid as i32, Signal::SIGTERM);
        }

        let display = std::env::var("DISPLAY").unwrap_or_else(|_| ":0".to_string());
        let wayland = std::env::var("WAYLAND_DISPLAY").unwrap_or_else(|_| "wayland-1".to_string());
        let xdg_runtime = std::env::var("XDG_RUNTIME_DIR")
            .unwrap_or_else(|_| format!("/run/user/{}", get_current_uid()));

        let mut child = Command::new(&binary)
            .arg(wallpaper_path)
            .arg("--preview")
            .env("DISPLAY", &display)
            .env("WAYLAND_DISPLAY", &wayland)
            .env("XDG_RUNTIME_DIR", &xdg_runtime)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .context("Failed to spawn mural-runtime --preview")?;

        let pid = child.id();
        *self.preview_pid.lock().unwrap() = Some(pid);
        log::info!("[preview] mural-runtime --preview started (PID {})", pid);

        // The preview remains independent, while a reaper prevents a zombie on exit.
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    }

    /// Spawn a fully-detached child process (fire-and-forget).
    fn spawn_detached(&self, binary: &str, args: &[String], label: &str) -> Result<()> {
        let args_str = args
            .iter()
            .map(|a| host_command::shell_quote(a))
            .collect::<Vec<_>>()
            .join(" ");

        let shell_cmd = format!(
            "{env}setsid {bin} {args_str} </dev/null >/dev/null 2>&1 &",
            env = host_command::session_env_assignments(),
            bin = host_command::shell_quote(binary),
        );

        log::info!("[{}] {}", label, shell_cmd);

        let mut child = host_command::command("sh")
            .args(["-c", &shell_cmd])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| anyhow!("Failed to spawn {}: {}", label, e))?;
        let pid = child.id();
        log::info!("[{}] spawned PID {}", label, pid);
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    }

    /// Stop the running preview process if any.
    pub fn stop_preview(&self) -> Result<()> {
        if let Some(pid) = self.preview_pid.lock().unwrap().take() {
            let _ = send_signal(pid as i32, Signal::SIGTERM);
            log::info!("[preview] Sent SIGTERM to preview PID {}", pid);
        }
        Ok(())
    }

    /// Returns true if a preview process is still alive.
    pub fn is_preview_running(&self) -> bool {
        let mut guard = self.preview_pid.lock().unwrap();
        if let Some(pid) = *guard {
            if is_process_alive(pid as i32) {
                return true;
            }
            // Process has exited — clear the stale PID.
            *guard = None;
        }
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
        // Keep renderers running on app close, but reap direct children when they exit.
        if let Some(mut child) = self.current_process.lock().unwrap().take() {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
        if let Some(client) = self.native_runtime.lock().unwrap().take() {
            client.stop();
        }
    }
}

/// Where lwe packages put the CEF runtime (AUR linux-wallpaperengine[-git]
/// installs to /opt/linux-wallpaperengine behind a /usr/bin wrapper script).
pub(crate) const LWE_CEF_CANDIDATES: &[&str] = &[
    "/opt/linux-wallpaperengine/libcef.so",
    "/usr/lib/linux-wallpaperengine/libcef.so",
    "/usr/local/lib/linux-wallpaperengine/libcef.so",
];

/// Whether `dir` is a Wallpaper Engine project whose `project.json` type is "web".
fn is_workshop_web_project(dir: &Path) -> bool {
    std::fs::read_to_string(dir.join("project.json"))
        .ok()
        .and_then(|s| {
            serde_json::from_str::<serde_json::Value>(s.trim_start_matches('\u{feff}')).ok()
        })
        .and_then(|v| {
            v.get("type")?
                .as_str()
                .map(|t| t.eq_ignore_ascii_case("web"))
        })
        .unwrap_or(false)
}

/// File existence on the host (inside Flatpak the sandbox cannot see /opt).
fn host_file_exists(path: &str) -> bool {
    if host_command::is_flatpak() {
        host_command::command("test")
            .arg("-f")
            .arg(path)
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    } else {
        Path::new(path).is_file()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_workshop_web_projects() {
        let dir = std::env::temp_dir().join(format!("mural-webproj-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pj = dir.join("project.json");
        std::fs::write(&pj, "\u{feff}{\"type\": \"Web\", \"file\": \"index.html\"}").unwrap();
        assert!(is_workshop_web_project(&dir));
        std::fs::write(&pj, r#"{"type": "scene"}"#).unwrap();
        assert!(!is_workshop_web_project(&dir));
        std::fs::remove_file(&pj).unwrap();
        assert!(!is_workshop_web_project(&dir));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn detection_backs_off_when_nothing_runs() {
        let mut schedule = DetectionSchedule::default();
        let secs = |d: Duration| d.as_secs();
        assert_eq!(secs(schedule.on_miss()), 30);
        assert_eq!(secs(schedule.on_miss()), 60);
        assert_eq!(secs(schedule.on_miss()), 120);
        assert_eq!(secs(schedule.on_miss()), 120);

        // A start/stop command: quick retries, then the backoff from the start.
        schedule.on_request();
        for _ in 0..SETTLE_CHECKS {
            assert_eq!(schedule.on_miss(), SETTLE_INTERVAL);
        }
        assert_eq!(secs(schedule.on_miss()), 30);

        schedule.on_found();
        assert_eq!(secs(schedule.on_miss()), 30);
    }

    #[test]
    fn detection_is_reported_only_when_it_changes() {
        let mut last = None;
        assert!(detection_changed(&mut last, Some("/w/a")));
        assert!(!detection_changed(&mut last, Some("/w/a")));
        assert!(detection_changed(&mut last, Some("/w/b")));
        assert!(detection_changed(&mut last, None));
        assert!(!detection_changed(&mut last, None));
        assert!(detection_changed(&mut last, Some("/w/b")));
    }

    #[test]
    fn test_find_wallpaperengine() {
        let result = WallpaperManager::find_linux_wallpaperengine();
        println!("linux-wallpaperengine found: {}", result.is_ok());
    }

    fn write_file(dir: &std::path::Path, name: &str, content: &str) {
        std::fs::write(dir.join(name), content).unwrap();
    }

    #[test]
    fn test_detect_kind_steam_workshop() {
        let dir = std::env::temp_dir().join("mural_detect_steam");
        std::fs::create_dir_all(&dir).unwrap();
        write_file(
            &dir,
            "project.json",
            r#"{"title":"Steam","type":"web","file":"index.html"}"#,
        );
        // No mural.json → SteamWorkshop
        assert_eq!(detect_wallpaper_kind(&dir), WallpaperKind::SteamWorkshop);
    }

    #[test]
    fn test_detect_kind_mural_web() {
        let dir = std::env::temp_dir().join("mural_detect_web");
        std::fs::create_dir_all(&dir).unwrap();
        write_file(
            &dir,
            "mural.json",
            r#"{
            "version":"1","type":"web","title":"Web","entry":"index.html"
        }"#,
        );
        assert_eq!(detect_wallpaper_kind(&dir), WallpaperKind::MuralWeb);
    }

    #[test]
    fn test_detect_kind_mural_shader() {
        let dir = std::env::temp_dir().join("mural_detect_shader");
        std::fs::create_dir_all(&dir).unwrap();
        write_file(
            &dir,
            "mural.json",
            r#"{
            "version":"1","type":"shader","title":"Shader","entry":"main.glsl"
        }"#,
        );
        assert_eq!(detect_wallpaper_kind(&dir), WallpaperKind::MuralShader);
    }

    #[test]
    fn test_detect_kind_mural_video() {
        let dir = std::env::temp_dir().join("mural_detect_video");
        std::fs::create_dir_all(&dir).unwrap();
        write_file(
            &dir,
            "mural.json",
            r#"{
            "version":"1","type":"video","title":"Video","entry":"clip.mp4"
        }"#,
        );
        assert_eq!(detect_wallpaper_kind(&dir), WallpaperKind::MuralVideo);
    }

    #[test]
    fn test_detect_kind_mural_scene() {
        let dir = std::env::temp_dir().join("mural_detect_scene");
        std::fs::create_dir_all(&dir).unwrap();
        write_file(
            &dir,
            "mural.json",
            r#"{
            "version":"1","type":"scene","title":"My Scene","entry":"__scene_harness.html","layers":[]
        }"#,
        );
        assert_eq!(detect_wallpaper_kind(&dir), WallpaperKind::MuralScene);
    }

    #[test]
    fn test_detect_kind_invalid_mural_json_falls_back() {
        let dir = std::env::temp_dir().join("mural_detect_invalid");
        std::fs::create_dir_all(&dir).unwrap();
        write_file(&dir, "mural.json", "not valid json {{{");
        // Malformed mural.json → falls back to SteamWorkshop
        assert_eq!(detect_wallpaper_kind(&dir), WallpaperKind::SteamWorkshop);
    }
}
