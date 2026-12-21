//! MPV-based video wallpaper renderer.
//!
//! Spawns `mpv` with desktop-background flags and, on X11, sets EWMH window type
//! hints so the compositor places it behind all other windows.
//!
//! # Platform notes
//! - **X11**: uses xdotool + xprop to mark the window as `_NET_WM_WINDOW_TYPE_DESKTOP`.
//! - **Wayland**: MPV renders into an XWayland window; same EWMH approach works via
//!   XWayland. Native Wayland layer-shell support is deferred to mural-runtime.

use anyhow::{anyhow, Context, Result};
use std::path::Path;
use std::process::{Child, Stdio};

use super::manifest::{MuralManifest, VideoFit};
use crate::system::host_command;

// ── Public API ────────────────────────────────────────────────────────────────

/// A running MPV video wallpaper process.
pub struct MpvProcess {
    pub child: Child,
}

impl MpvProcess {
    /// Spawn MPV to play `video_path` as a desktop wallpaper according to `manifest`.
    ///
    /// MPV is started with setsid so it outlives the Tauri app process. After a short
    /// delay, EWMH desktop-type hints are applied via xprop (X11/XWayland).
    pub fn spawn(manifest: &MuralManifest, wallpaper_dir: &Path) -> Result<Self> {
        find_mpv()?;

        let video_path = manifest.entry_path(wallpaper_dir);
        if !video_path.exists() {
            return Err(anyhow!("Video file not found: '{}'", video_path.display()));
        }

        let args = build_mpv_args(manifest, &video_path.to_string_lossy());
        let window_title = mpv_window_title(manifest);

        log::info!(
            "[mpv] Spawning MPV for '{}' with args: {:?}",
            video_path.display(),
            args
        );

        let args_str = args
            .iter()
            .map(|a| shell_quote(a))
            .collect::<Vec<_>>()
            .join(" ");

        let shell_cmd = format!(
            "{env}setsid mpv {args} </dev/null >/dev/null 2>&1 &",
            env = host_command::session_env_assignments(),
            args = args_str,
        );

        log::debug!("[mpv] Shell command: {}", shell_cmd);

        let child = host_command::command("sh")
            .args(["-c", &shell_cmd])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .context("Failed to spawn MPV")?;

        // Asynchronously apply EWMH desktop-type hints after MPV has had time to map its window.
        let title = window_title.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(800));
            if let Err(e) = apply_desktop_hints(&title) {
                log::warn!("[mpv] Failed to apply desktop hints: {}", e);
            }
        });

        Ok(Self { child })
    }
}

// ── Command construction ──────────────────────────────────────────────────────

fn build_mpv_args(manifest: &MuralManifest, video_path: &str) -> Vec<String> {
    let mut args = vec![
        // Window appearance — borderless, no OSD
        "--no-border".to_string(),
        "--no-osc".to_string(),
        "--no-input-default-bindings".to_string(),
        // Window title for EWMH identification
        format!("--title={}", mpv_window_title(manifest)),
        // Stay below other windows on X11/XWayland
        "--ontop=no".to_string(),
        "--x11-bypass-compositor=no".to_string(),
        // Maximise to fill screen without OS chrome
        "--geometry=100%x100%+0+0".to_string(),
    ];

    // Audio
    if manifest.muted {
        args.push("--mute=yes".to_string());
    }

    // Looping
    if manifest.loop_video {
        args.push("--loop-file=inf".to_string());
    }

    // Fit / scaling
    match manifest.fit {
        VideoFit::Cover => {
            // panscan=1.0 zooms to fill the screen (may crop edges)
            args.push("--panscan=1.0".to_string());
        }
        VideoFit::Contain => {
            // Default: letterbox/pillarbox
            args.push("--keepaspect=yes".to_string());
        }
        VideoFit::Stretch => {
            // Distort to fill
            args.push("--keepaspect=no".to_string());
        }
    }

    args.push(video_path.to_string());
    args
}

/// Stable window title used to find the MPV window via xdotool.
fn mpv_window_title(manifest: &MuralManifest) -> String {
    format!("mural-mpv-{}", manifest.title.replace(' ', "-"))
}

// ── EWMH desktop hints ────────────────────────────────────────────────────────

/// Set `_NET_WM_WINDOW_TYPE_DESKTOP` and `_NET_WM_STATE_BELOW` on the MPV window.
fn apply_desktop_hints(window_title: &str) -> Result<()> {
    // Find the window by its title
    let output = host_command::command("xdotool")
        .args(["search", "--name", window_title])
        .output()
        .context("xdotool not found — install xdotool for X11 desktop positioning")?;

    if !output.status.success() {
        return Err(anyhow!(
            "xdotool search found no window named '{}'",
            window_title
        ));
    }

    let window_id = String::from_utf8_lossy(&output.stdout)
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .to_string();

    if window_id.is_empty() {
        return Err(anyhow!("No window found with title '{}'", window_title));
    }

    log::info!("[mpv] Applying desktop hints to window {}", window_id);

    // _NET_WM_WINDOW_TYPE = DESKTOP
    host_command::command("xprop")
        .args([
            "-id",
            &window_id,
            "-f",
            "_NET_WM_WINDOW_TYPE",
            "32a",
            "-set",
            "_NET_WM_WINDOW_TYPE",
            "_NET_WM_WINDOW_TYPE_DESKTOP",
        ])
        .output()
        .ok();

    // _NET_WM_STATE = BELOW
    host_command::command("xprop")
        .args([
            "-id",
            &window_id,
            "-f",
            "_NET_WM_STATE",
            "32a",
            "-set",
            "_NET_WM_STATE",
            "_NET_WM_STATE_BELOW",
        ])
        .output()
        .ok();

    Ok(())
}

// ── Helpers ───────────────────────────────────────────────────────────────────

/// Verify MPV is available in PATH.
fn find_mpv() -> Result<()> {
    host_command::which("mpv")
        .ok_or_else(|| anyhow!("mpv not found in PATH. Install mpv to play video wallpapers."))?;
    Ok(())
}

/// Simple single-quote shell escaping.
fn shell_quote(s: &str) -> String {
    if s.is_empty() {
        return "''".to_string();
    }
    if !s.contains(['\'', ' ', '"', '$', '`', '\\', '!']) {
        return s.to_string();
    }
    format!("'{}'", s.replace('\'', "'\\''"))
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wallpaper::manifest::{VideoFit, WallpaperType};
    use std::collections::HashMap;

    fn video_manifest(fit: VideoFit, muted: bool, loop_video: bool) -> MuralManifest {
        MuralManifest {
            version: "1".to_string(),
            wallpaper_type: WallpaperType::Video,
            title: "Test Video".to_string(),
            description: String::new(),
            author: String::new(),
            tags: vec![],
            entry: "clip.mp4".to_string(),
            preview: None,
            audio: false,
            audio_gain: None,
            scene_size: None,
            legacy_bloom: None,
            camera_shake: None,
            camera_zoom: None,
            camera_path: None,
            hdr: false,
            media: false,
            disable_dmabuf: false,
            script_layers: Vec::new(),
            properties: HashMap::new(),
            loop_video,
            fit,
            muted,
            layers: vec![],
            groups: vec![],
            property_groups: vec![],
            buffers: vec![],
            source: None,
        }
    }

    #[test]
    fn test_args_cover_muted_looped() {
        let m = video_manifest(VideoFit::Cover, true, true);
        let args = build_mpv_args(&m, "/tmp/clip.mp4");
        assert!(args.contains(&"--mute=yes".to_string()));
        assert!(args.contains(&"--loop-file=inf".to_string()));
        assert!(args.contains(&"--panscan=1.0".to_string()));
        assert!(args.last().unwrap() == "/tmp/clip.mp4");
    }

    #[test]
    fn test_args_contain_not_muted_no_loop() {
        let m = video_manifest(VideoFit::Contain, false, false);
        let args = build_mpv_args(&m, "/tmp/clip.mp4");
        assert!(!args.contains(&"--mute=yes".to_string()));
        assert!(!args.contains(&"--loop-file=inf".to_string()));
        assert!(args.contains(&"--keepaspect=yes".to_string()));
    }

    #[test]
    fn test_args_stretch() {
        let m = video_manifest(VideoFit::Stretch, false, false);
        let args = build_mpv_args(&m, "/tmp/clip.mp4");
        assert!(args.contains(&"--keepaspect=no".to_string()));
    }

    #[test]
    fn test_window_title() {
        let m = video_manifest(VideoFit::Cover, false, false);
        let title = mpv_window_title(&m);
        assert_eq!(title, "mural-mpv-Test-Video");
    }

    #[test]
    fn test_shell_quote() {
        assert_eq!(shell_quote("hello"), "hello");
        assert_eq!(shell_quote("hello world"), "'hello world'");
        assert_eq!(shell_quote("it's"), "'it'\\''s'");
        assert_eq!(shell_quote(""), "''");
    }

    #[test]
    fn test_find_mpv_no_panic() {
        // Either mpv is found or we get a clear error — either way, no panic
        let _ = find_mpv();
    }
}
