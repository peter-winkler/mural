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
mod media;
mod occlusion;
mod runtime;
mod settings;

use anyhow::{bail, Result};
use std::path::PathBuf;

fn main() -> Result<()> {
    // Use system malloc instead of WebKit's bmalloc. bmalloc's libpas allocator
    // runs a scavenger that, on this WebKitGTK build, spins a thread at 100% CPU
    // in pas_thread_local_cache_for_all → pas_lock_lock_slow → sched_yield (lock
    // contention during JSC thread suspension), starving the renderer and
    // freezing the wallpaper. Must be set before WebKit/GTK initialise any
    // threads. Safe here: still single-threaded at the top of main().
    std::env::set_var("Malloc", "1");

    env_logger::init();

    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|arg| arg == "--print-webext-dir") {
        println!("{}", runtime::resolve_webext_dir()?.display());
        return Ok(());
    }
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!("Usage: mural-runtime <wallpaper_dir> [--socket <path>] [--monitor <index>] [--preview]\n       mural-runtime --print-webext-dir");
        return Ok(());
    }
    if args.len() < 2 || args[1].starts_with('-') {
        eprintln!("Usage: mural-runtime <wallpaper_dir> [--socket <path>] [--monitor <index>]");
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

    let preview = args.contains(&"--preview".to_string());

    // PID file lives next to the socket (same name, .pid extension).
    let pid_path = socket_path.with_extension("pid");

    log::info!(
        "Starting mural-runtime: wallpaper='{}' socket='{}' monitor={} preview={}",
        wallpaper_dir.display(),
        socket_path.display(),
        monitor_index,
        preview
    );

    runtime::run(wallpaper_dir, socket_path, pid_path, monitor_index, preview)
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
    let xdg_runtime = std::env::var("XDG_RUNTIME_DIR")
        .unwrap_or_else(|_| format!("/run/user/{}", read_uid()));
    PathBuf::from(xdg_runtime).join(format!("mural-{}.sock", std::process::id()))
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
