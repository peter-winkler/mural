//! mural-runtime — Mural native wallpaper renderer.
//!
//! Renders Mural web and shader wallpapers in a WebKitGTK WebView positioned
//! as the desktop background via the Wayland layer-shell protocol (with an
//! X11 fallback). Accepts property and audio updates over a Unix socket.
//!
//! Usage:
//!   mural-runtime <wallpaper_dir> [--socket <path>] [--monitor <index>] [--preview]

mod audio;
mod desktop;
mod ipc;
mod lease;
mod media;
mod media_http;
mod occlusion;
mod outputs;
mod tray;
mod runtime;
mod settings;

use anyhow::{bail, Result};
use std::path::PathBuf;

fn main() -> Result<()> {
    // Before anything connects to Wayland: see outputs::inherited_wayland_socket.
    outputs::inherited_wayland_socket();
    // Use system malloc instead of WebKit's bmalloc. bmalloc's libpas allocator
    // runs a scavenger that, on this WebKitGTK build, spins a thread at 100% CPU
    // in pas_thread_local_cache_for_all → pas_lock_lock_slow → sched_yield (lock
    // contention during JSC thread suspension), starving the renderer and
    // freezing the wallpaper. Must be set before WebKit/GTK initialise any
    // threads. Safe here: still single-threaded at the top of main().
    std::env::set_var("Malloc", "1");

    env_logger::init();

    // Read before GTK/WebKit start: the fps setting becomes WebKit's display
    // refresh throttle, which must be in the environment while single-threaded.
    let app_settings = settings::Settings::load();
    set_webkit_refresh_throttle(app_settings.fps);

    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|arg| arg == "--print-webext-dir") {
        println!("{}", runtime::resolve_webext_dir()?.display());
        return Ok(());
    }
    if args.iter().any(|arg| arg == "--list-outputs") {
        println!("{}", serde_json::to_string(&outputs::list()?)?);
        return Ok(());
    }
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!("Usage: mural-runtime <wallpaper_dir> [--socket <path>] [--output <connector>] [--monitor <index>] [--preview]\n       mural-runtime --list-outputs\n       mural-runtime --print-webext-dir");
        return Ok(());
    }
    if args.len() < 2 || args[1].starts_with('-') {
        eprintln!("Usage: mural-runtime <wallpaper_dir> [--socket <path>] [--output <connector>] [--monitor <index>] [--preview]\n       mural-runtime --list-outputs");
        std::process::exit(1);
    }

    let wallpaper_dir = PathBuf::from(&args[1]);
    if !wallpaper_dir.exists() {
        bail!("Wallpaper directory not found: {}", wallpaper_dir.display());
    }

    let socket_path = parse_flag(&args, "--socket")
        .map(PathBuf::from)
        .unwrap_or_else(default_socket_path);

    let monitor_index: u32 = parse_flag(&args, "--monitor")
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);

    let output_name = parse_flag(&args, "--output").map(str::to_owned);
    let output = match output_name.as_deref() {
        Some(name) => {
            let outputs = outputs::list()?;
            match outputs.into_iter().find(|output| output.name == name) {
                Some(output) => Some(output),
                None => {
                    log::warn!("Wayland output '{name}' not found; falling back to --monitor {monitor_index}");
                    None
                }
            }
        }
        None => None,
    };
    let preview = args.contains(&"--preview".to_string());

    // PID file lives next to the socket (same name, .pid extension).
    let pid_path = socket_path.with_extension("pid");

    log::info!(
        "Starting mural-runtime: wallpaper='{}' socket='{}' output={:?} monitor={} preview={}",
        wallpaper_dir.display(),
        socket_path.display(),
        output_name,
        monitor_index,
        preview
    );

    runtime::run(
        wallpaper_dir,
        socket_path,
        pid_path,
        monitor_index,
        output,
        preview,
        app_settings,
    )
}

const WEBKIT_REFRESH_THROTTLE_VAR: &str = "WEBKIT_DISPLAY_REFRESH_THROTTLE_FPS";

/// Throttle WebKit's display link, and so the page's requestAnimationFrame
/// rate, to `fps`. WebKit reads the variable in the UI process when it creates
/// the display link (Source/WebKit/UIProcess/glib/DisplayLinkGLib.cpp,
/// `DisplayLink::platformInitialize`) and accepts it only when it divides the
/// display's whole-Hz refresh rate; any other value is logged and ignored, and
/// the harness frame cap (`window.__muralFps`) still holds the rate. 0 means
/// uncapped; a value the user already exported wins.
fn set_webkit_refresh_throttle(fps: u32) {
    let exported = std::env::var_os(WEBKIT_REFRESH_THROTTLE_VAR).is_some();
    if let Some(value) = webkit_refresh_throttle(fps, exported) {
        log::info!("[runtime] {WEBKIT_REFRESH_THROTTLE_VAR}={value}");
        std::env::set_var(WEBKIT_REFRESH_THROTTLE_VAR, value);
    }
}

fn webkit_refresh_throttle(fps: u32, already_set: bool) -> Option<String> {
    (fps > 0 && !already_set).then(|| fps.to_string())
}

#[cfg(test)]
mod refresh_throttle_tests {
    use super::webkit_refresh_throttle;

    #[test]
    fn fps_setting_becomes_the_throttle_unless_uncapped_or_exported() {
        assert_eq!(webkit_refresh_throttle(30, false).as_deref(), Some("30"));
        assert_eq!(webkit_refresh_throttle(0, false), None);
        assert_eq!(webkit_refresh_throttle(30, true), None);
    }
}

fn parse_flag<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.windows(2).find_map(|pair| {
        if pair[0] == flag {
            Some(pair[1].as_str())
        } else {
            None
        }
    })
}

fn default_socket_path() -> PathBuf {
    let xdg_runtime =
        std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| format!("/run/user/{}", read_uid()));
    let dir = PathBuf::from(xdg_runtime);
    // Under Flatpak each sandbox has a private XDG_RUNTIME_DIR and its own pid
    // namespace, so a mural-<pid>.sock there is invisible to the app. The
    // per-app directory is shared by every sandbox of this app; the name is
    // fixed, the one the app looks for (native_runtime::runtime_socket_path).
    if let Some(app_id) = std::env::var_os("FLATPAK_ID") {
        let shared = dir.join("app").join(app_id);
        if shared.is_dir() {
            return shared.join("mural-runtime.sock");
        }
    }
    sweep_stale_runtime_files(&dir);
    dir.join(format!("mural-{}.sock", std::process::id()))
}

/// Remove `mural-<pid>.sock` / `mural-<pid>.pid` left behind by instances that
/// died without cleaning up (SIGKILL, crashes, older builds). Only files whose
/// PID is no longer running are touched.
fn sweep_stale_runtime_files(dir: &std::path::Path) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid) = stale_candidate_pid(&name.to_string_lossy()) else { continue };
        if !std::path::Path::new(&format!("/proc/{pid}")).exists() {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// The PID in a `mural-<pid>.sock` / `mural-<pid>.pid` file name.
fn stale_candidate_pid(name: &str) -> Option<u32> {
    let stem = name.strip_prefix("mural-")?;
    let digits = stem.strip_suffix(".sock").or_else(|| stem.strip_suffix(".pid"))?;
    digits.parse().ok()
}

#[cfg(test)]
mod sweep_tests {
    use super::*;

    #[test]
    fn only_pid_named_files_are_candidates() {
        assert_eq!(stale_candidate_pid("mural-1234.sock"), Some(1234));
        assert_eq!(stale_candidate_pid("mural-1234.pid"), Some(1234));
        assert_eq!(stale_candidate_pid("mural-runtime.sock"), None);
        assert_eq!(stale_candidate_pid("mural-12x.sock"), None);
        assert_eq!(stale_candidate_pid("other-1.sock"), None);
    }

    #[test]
    fn sweep_removes_dead_and_keeps_live() {
        let dir = std::env::temp_dir().join(format!("mural-sweep-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let live = dir.join(format!("mural-{}.sock", std::process::id()));
        let dead = dir.join("mural-4000000000.pid");
        std::fs::write(&live, "").unwrap();
        std::fs::write(&dead, "").unwrap();
        sweep_stale_runtime_files(&dir);
        assert!(live.exists() && !dead.exists());
        let _ = std::fs::remove_dir_all(dir);
    }
}

fn read_uid() -> u32 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("Uid:"))
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|u| u.parse().ok())
        })
        .unwrap_or(1000)
}
