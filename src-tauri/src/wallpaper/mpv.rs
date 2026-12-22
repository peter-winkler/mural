//! MPV-based video wallpaper renderer.
//!
//! Spawns `mpv` with desktop-background flags and, on X11, sets EWMH window type
//! hints so the compositor places it behind all other windows.
//!
//! mpv is started detached (its own session, outliving the app) with a JSON IPC
//! socket, `mural-mpv-<output>.sock`. Pause, resume and quit go over that
//! socket, and a running mpv is found again by it after an app restart; its PID
//! is kept only as a fallback for when the socket does not answer.
//!
//! # Platform notes
//! - **X11**: uses xdotool + xprop to mark the window as `_NET_WM_WINDOW_TYPE_DESKTOP`.
//! - **Wayland**: MPV renders into an XWayland window; same EWMH approach works via
//!   XWayland. Native Wayland layer-shell support is deferred to mural-runtime.
//! - **Flatpak**: mpv is a host process. Its socket lives in the per-app runtime
//!   directory, which the host and the sandbox see at the same path.

use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::manifest::{MuralManifest, VideoFit};
use super::process::RendererPid;
use crate::system::host_command;

/// How long `spawn` waits for mpv to open its IPC socket.
const SOCKET_READY_TIMEOUT: Duration = Duration::from_secs(5);
/// Read/write timeout for one IPC request.
const IPC_TIMEOUT: Duration = Duration::from_secs(2);
const SOCKET_PREFIX: &str = "mural-mpv-";
const SOCKET_SUFFIX: &str = ".sock";

// ── Public API ────────────────────────────────────────────────────────────────

/// A running MPV video wallpaper, reached through its IPC socket.
pub struct MpvProcess {
    socket_path: PathBuf,
    /// mpv's PID (a host PID under Flatpak), used only when the socket does not answer.
    pid: Option<RendererPid>,
}

impl MpvProcess {
    /// Spawn MPV to play `video_path` as a desktop wallpaper according to `manifest`.
    ///
    /// MPV is started with setsid so it outlives the Tauri app process. Returns once
    /// its IPC socket answers. After a short delay, EWMH desktop-type hints are
    /// applied via xprop (X11/XWayland).
    pub fn spawn(
        manifest: &MuralManifest,
        wallpaper_dir: &Path,
        output: Option<&str>,
    ) -> Result<Self> {
        find_mpv()?;

        let video_path = manifest.entry_path(wallpaper_dir);
        if !video_path.exists() {
            return Err(anyhow!("Video file not found: '{}'", video_path.display()));
        }

        let socket_dir = mpv_socket_dir();
        std::fs::create_dir_all(&socket_dir)
            .with_context(|| format!("Failed to create {}", socket_dir.display()))?;
        let socket_path = socket_dir.join(socket_file_name(output));
        // An mpv still on this socket (e.g. started before an app restart) would
        // keep decoding behind the new one.
        if let Some(previous) = Self::at(&socket_path) {
            previous.quit();
        }
        let _ = std::fs::remove_file(&socket_path);

        let args = build_mpv_args(manifest, &video_path.to_string_lossy(), &socket_path);
        let window_title = mpv_window_title(manifest);

        log::info!(
            "[mpv] Spawning MPV for '{}' with args: {:?}",
            video_path.display(),
            args
        );

        let pid = host_command::spawn_detached("mpv", &args).context("Failed to spawn MPV")?;
        let process = Self {
            socket_path,
            pid: Some(RendererPid::of_host_command(pid as i32)),
        };
        process.wait_until_ready()?;
        log::info!(
            "[mpv] PID {} answering at {}",
            pid,
            process.socket_path.display()
        );

        // Asynchronously apply EWMH desktop-type hints after MPV has had time to map its window.
        let title = window_title.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(800));
            if let Err(e) = apply_desktop_hints(&title) {
                log::warn!("[mpv] Failed to apply desktop hints: {}", e);
            }
        });

        Ok(process)
    }

    /// A Mural mpv answering on any output's socket, e.g. one left running by a
    /// previous app session.
    pub fn find_running() -> Option<Self> {
        Self::all_running_in(&mpv_socket_dir()).into_iter().next()
    }

    /// Every Mural mpv answering on a socket in the socket directory.
    pub fn all_running() -> Vec<Self> {
        Self::all_running_in(&mpv_socket_dir())
    }

    fn all_running_in(dir: &Path) -> Vec<Self> {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return Vec::new();
        };
        let mut sockets: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with(SOCKET_PREFIX) && n.ends_with(SOCKET_SUFFIX))
            })
            .collect();
        sockets.sort();
        sockets.iter().filter_map(|p| Self::at(p)).collect()
    }

    /// The mpv answering at `socket_path`, if any, with its PID asked over IPC.
    fn at(socket_path: &Path) -> Option<Self> {
        let pid = ipc_request(socket_path, &[json!("get_property"), json!("pid")]).ok()?;
        Some(Self {
            socket_path: socket_path.to_path_buf(),
            pid: pid
                .as_i64()
                .map(|pid| RendererPid::of_host_command(pid as i32)),
        })
    }

    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    /// Whether mpv answers on its socket. No process is spawned, so this is
    /// cheap enough to poll, also under Flatpak.
    pub fn is_alive(&self) -> bool {
        UnixStream::connect(&self.socket_path).is_ok()
    }

    /// Pause or resume playback over IPC (SIGSTOP/SIGCONT to the PID if the
    /// socket does not answer).
    pub fn set_paused(&self, paused: bool) -> Result<()> {
        match ipc_request(
            &self.socket_path,
            &[json!("set_property"), json!("pause"), json!(paused)],
        ) {
            Ok(_) => Ok(()),
            Err(ipc_err) => {
                let Some(pid) = self.pid else {
                    return Err(ipc_err.context("mpv IPC failed"));
                };
                log::warn!("[mpv] IPC failed ({ipc_err}); signalling PID {}", pid.pid);
                let signal = if paused {
                    nix::sys::signal::Signal::SIGSTOP
                } else {
                    nix::sys::signal::Signal::SIGCONT
                };
                pid.signal("mpv", signal)
            }
        }
    }

    /// Ask mpv to quit over IPC; SIGTERM (then SIGKILL) to the PID if the
    /// socket does not take the request.
    pub fn quit(&self) {
        log::info!("[mpv] Quitting mpv at {}", self.socket_path.display());
        if let Err(e) = send_ipc_quit(&self.socket_path) {
            if let Some(pid) = self.pid {
                log::warn!("[mpv] IPC quit failed ({e}); terminating PID {}", pid.pid);
                pid.terminate("mpv", Duration::from_millis(200));
            }
        }
    }

    /// The Mural wallpaper directory of the file mpv is playing: the nearest
    /// ancestor holding a `mural.json`.
    pub fn wallpaper_dir(&self) -> Option<PathBuf> {
        let playing =
            ipc_request(&self.socket_path, &[json!("get_property"), json!("path")]).ok()?;
        wallpaper_dir_of(Path::new(playing.as_str()?))
    }

    /// Wait for mpv's socket to answer, failing early if mpv already exited.
    fn wait_until_ready(&self) -> Result<()> {
        let deadline = Instant::now() + SOCKET_READY_TIMEOUT;
        while Instant::now() < deadline {
            if self.is_alive() {
                return Ok(());
            }
            // Existence only: the command line reads empty while setsid execs
            // mpv. A host PID is not checked, which would spawn on every pass.
            if let Some(pid) = self.pid.filter(|p| !p.on_host) {
                if !Path::new(&format!("/proc/{}", pid.pid)).exists() {
                    bail!("mpv exited during startup (PID {})", pid.pid);
                }
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        if let Some(pid) = self.pid {
            pid.terminate("mpv", Duration::from_millis(200));
        }
        bail!(
            "mpv did not open its IPC socket {} within {:?}",
            self.socket_path.display(),
            SOCKET_READY_TIMEOUT
        )
    }
}

/// Directory for mpv's IPC sockets. Under Flatpak the per-app runtime directory
/// (see `native_runtime::shared_runtime_dir`): host mpv creates its socket there
/// and the sandboxed app reaches it at the same path. Natively a `mural/`
/// subdirectory of `$XDG_RUNTIME_DIR`, outside `scripts/mural-inhibit`'s
/// `$XDG_RUNTIME_DIR/mural-*.sock` glob, which speaks mural-runtime's protocol.
fn mpv_socket_dir() -> PathBuf {
    let dir = super::native_runtime::shared_runtime_dir();
    if host_command::is_flatpak() {
        dir
    } else {
        dir.join("mural")
    }
}

/// `mural-mpv-<output>.sock`, with the output name reduced to file-name-safe characters.
fn socket_file_name(output: Option<&str>) -> String {
    let output = output
        .map(str::trim)
        .filter(|o| !o.is_empty())
        .unwrap_or("default");
    let safe: String = output
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect();
    format!("{SOCKET_PREFIX}{safe}{SOCKET_SUFFIX}")
}

fn wallpaper_dir_of(video: &Path) -> Option<PathBuf> {
    video
        .ancestors()
        .skip(1)
        .take(4)
        .find(|dir| dir.join("mural.json").is_file())
        .map(Path::to_path_buf)
}

// ── JSON IPC ──────────────────────────────────────────────────────────────────

/// One mpv JSON IPC request line, e.g. `{"command":["set_property","pause",true]}`.
fn ipc_command_line(command: &[Value]) -> String {
    let mut line = json!({ "command": command }).to_string();
    line.push('\n');
    line
}

/// The outcome carried by one line mpv sent, or `None` for an event line
/// (mpv interleaves `{"event":...}` lines with replies).
fn parse_ipc_reply(line: &str) -> Option<Result<Value>> {
    let reply: Value = serde_json::from_str(line).ok()?;
    if reply.get("event").is_some() {
        return None;
    }
    let error = reply.get("error")?.as_str()?;
    Some(if error == "success" {
        Ok(reply.get("data").cloned().unwrap_or(Value::Null))
    } else {
        Err(anyhow!("mpv refused the request: {error}"))
    })
}

/// Send one command over mpv's socket and return its `data`.
fn ipc_request(socket_path: &Path, command: &[Value]) -> Result<Value> {
    let mut stream = connect(socket_path)?;
    stream.write_all(ipc_command_line(command).as_bytes())?;
    for line in BufReader::new(stream).lines() {
        if let Some(reply) = parse_ipc_reply(&line?) {
            return reply;
        }
    }
    bail!("mpv closed its IPC connection without replying")
}

/// Send `quit`. mpv may close the connection before replying, so a request
/// that was written counts as delivered.
fn send_ipc_quit(socket_path: &Path) -> Result<()> {
    let mut stream = connect(socket_path)?;
    stream.write_all(ipc_command_line(&[json!("quit")]).as_bytes())?;
    let mut reply = String::new();
    let _ = BufReader::new(stream).read_line(&mut reply);
    Ok(())
}

fn connect(socket_path: &Path) -> Result<UnixStream> {
    let stream = UnixStream::connect(socket_path)
        .with_context(|| format!("mpv not answering at {}", socket_path.display()))?;
    stream.set_read_timeout(Some(IPC_TIMEOUT))?;
    stream.set_write_timeout(Some(IPC_TIMEOUT))?;
    Ok(stream)
}

// ── Command construction ──────────────────────────────────────────────────────

fn build_mpv_args(manifest: &MuralManifest, video_path: &str, socket_path: &Path) -> Vec<String> {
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
        // JSON IPC: pause, resume, quit, and finding this mpv after an app restart
        format!("--input-ipc-server={}", socket_path.display()),
        // A wallpaper must not keep the screen from blanking or locking
        "--stop-screensaver=no".to_string(),
        // Decode on the GPU where mpv knows it to be reliable (mpv defaults to
        // software decoding); the GPU API and video output stay mpv's (and the
        // user's mpv.conf's) choice, since a forced one fails on some drivers
        "--hwdec=auto-safe".to_string(),
        // For software decoding: a few threads keep up with a looping wallpaper
        // without one frame thread (and buffered frame) per core
        "--vd-lavc-threads=4".to_string(),
        // Local files need no stream cache; cap the demuxer's read-ahead too
        "--cache=no".to_string(),
        "--demuxer-max-bytes=32MiB".to_string(),
    ];

    // Audio: a muted wallpaper selects no audio track at all, so nothing is
    // decoded and no audio output is opened
    if manifest.muted {
        args.push("--no-audio".to_string());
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
            user_properties: Default::default(),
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

    fn args(fit: VideoFit, muted: bool, loop_video: bool) -> Vec<String> {
        let m = video_manifest(fit, muted, loop_video);
        build_mpv_args(
            &m,
            "/tmp/clip.mp4",
            Path::new("/run/user/1000/mural/mural-mpv-DP-1.sock"),
        )
    }

    #[test]
    fn test_args_cover_muted_looped() {
        let args = args(VideoFit::Cover, true, true);
        assert!(args.contains(&"--no-audio".to_string()));
        assert!(!args.contains(&"--mute=yes".to_string()));
        assert!(args.contains(&"--loop-file=inf".to_string()));
        assert!(args.contains(&"--panscan=1.0".to_string()));
        assert!(args.last().unwrap() == "/tmp/clip.mp4");
    }

    #[test]
    fn test_args_contain_not_muted_no_loop() {
        let args = args(VideoFit::Contain, false, false);
        assert!(!args.contains(&"--no-audio".to_string()));
        assert!(!args.contains(&"--loop-file=inf".to_string()));
        assert!(args.contains(&"--keepaspect=yes".to_string()));
    }

    #[test]
    fn test_args_stretch() {
        let args = args(VideoFit::Stretch, false, false);
        assert!(args.contains(&"--keepaspect=no".to_string()));
    }

    #[test]
    fn test_args_ipc_socket_and_efficiency_options() {
        let args = args(VideoFit::Cover, false, true);
        for expected in [
            "--input-ipc-server=/run/user/1000/mural/mural-mpv-DP-1.sock",
            "--stop-screensaver=no",
            "--hwdec=auto-safe",
            "--vd-lavc-threads=4",
            "--cache=no",
            "--demuxer-max-bytes=32MiB",
        ] {
            assert!(args.contains(&expected.to_string()), "missing {expected}");
        }
        // Options all precede the file.
        let file = args.iter().position(|a| a == "/tmp/clip.mp4").unwrap();
        assert_eq!(file, args.len() - 1);
    }

    #[test]
    fn test_socket_file_name() {
        assert_eq!(socket_file_name(Some("DP-1")), "mural-mpv-DP-1.sock");
        assert_eq!(socket_file_name(None), "mural-mpv-default.sock");
        assert_eq!(socket_file_name(Some("  ")), "mural-mpv-default.sock");
        assert_eq!(
            socket_file_name(Some("HDMI A/1")),
            "mural-mpv-HDMI_A_1.sock"
        );
    }

    #[test]
    fn test_ipc_command_lines() {
        assert_eq!(
            ipc_command_line(&[json!("set_property"), json!("pause"), json!(true)]),
            "{\"command\":[\"set_property\",\"pause\",true]}\n"
        );
        assert_eq!(
            ipc_command_line(&[json!("set_property"), json!("pause"), json!(false)]),
            "{\"command\":[\"set_property\",\"pause\",false]}\n"
        );
        assert_eq!(
            ipc_command_line(&[json!("quit")]),
            "{\"command\":[\"quit\"]}\n"
        );
    }

    #[test]
    fn test_parse_ipc_reply() {
        assert!(parse_ipc_reply(r#"{"event":"pause"}"#).is_none());
        assert!(parse_ipc_reply("not json").is_none());
        let ok = parse_ipc_reply(r#"{"data":1234,"request_id":0,"error":"success"}"#);
        assert_eq!(ok.unwrap().unwrap(), json!(1234));
        let none = parse_ipc_reply(r#"{"request_id":0,"error":"success"}"#);
        assert_eq!(none.unwrap().unwrap(), Value::Null);
        let refused = parse_ipc_reply(r#"{"request_id":0,"error":"property not found"}"#);
        assert!(refused.unwrap().is_err());
    }

    /// A one-connection fake mpv: records the request line, sends an event,
    /// then `reply`.
    fn fake_mpv(socket: &Path, reply: &'static str) -> std::thread::JoinHandle<String> {
        let listener = std::os::unix::net::UnixListener::bind(socket).unwrap();
        std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(stream.try_clone().unwrap())
                .read_line(&mut line)
                .unwrap();
            (&stream).write_all(b"{\"event\":\"pause\"}\n").unwrap();
            (&stream).write_all(reply.as_bytes()).unwrap();
            line
        })
    }

    fn temp_socket_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mural-mpv-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn test_pause_goes_over_ipc() {
        let dir = temp_socket_dir("pause");
        let socket = dir.join("mural-mpv-DP-1.sock");
        let process = MpvProcess {
            socket_path: socket.clone(),
            pid: None,
        };
        assert!(!process.is_alive());
        assert!(process.set_paused(true).is_err(), "no socket and no PID");

        let server = fake_mpv(&socket, "{\"request_id\":0,\"error\":\"success\"}\n");
        process.set_paused(true).unwrap();
        assert_eq!(
            server.join().unwrap(),
            "{\"command\":[\"set_property\",\"pause\",true]}\n"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_find_running_by_socket() {
        let dir = temp_socket_dir("find");
        // A stale socket file nobody listens on, and an unrelated socket.
        drop(std::os::unix::net::UnixListener::bind(dir.join("mural-mpv-HDMI-A-1.sock")).unwrap());
        drop(std::os::unix::net::UnixListener::bind(dir.join("mural-runtime.sock")).unwrap());
        assert!(MpvProcess::all_running_in(&dir).is_empty());

        let socket = dir.join("mural-mpv-DP-1.sock");
        let server = fake_mpv(
            &socket,
            "{\"data\":4242,\"request_id\":0,\"error\":\"success\"}\n",
        );
        let found = MpvProcess::all_running_in(&dir);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].socket_path(), socket);
        assert_eq!(found[0].pid.map(|p| p.pid), Some(4242));
        assert_eq!(
            server.join().unwrap(),
            "{\"command\":[\"get_property\",\"pid\"]}\n"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_wallpaper_dir_of_video() {
        let dir = temp_socket_dir("wpdir");
        std::fs::create_dir_all(dir.join("media")).unwrap();
        std::fs::write(dir.join("mural.json"), "{}").unwrap();
        assert_eq!(
            wallpaper_dir_of(&dir.join("media/clip.mp4")),
            Some(dir.clone())
        );
        assert_eq!(wallpaper_dir_of(&dir.join("clip.mp4")), Some(dir.clone()));
        assert_eq!(wallpaper_dir_of(Path::new("/nonexistent/clip.mp4")), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_window_title() {
        let m = video_manifest(VideoFit::Cover, false, false);
        let title = mpv_window_title(&m);
        assert_eq!(title, "mural-mpv-Test-Video");
    }

    /// Starts a real mpv. Run with a private runtime dir and an mpv config
    /// that needs no display or audio device, e.g.
    /// `XDG_RUNTIME_DIR=$tmp/xdg MPV_HOME=$tmp/mpvhome` (mpv.conf:
    /// `vo=null`, `ao=null`) and `MURAL_TEST_VIDEO_WALLPAPER=<dir with mural.json + video>`,
    /// then `cargo test real_mpv -- --ignored`.
    #[test]
    #[ignore]
    fn real_mpv_is_controlled_over_its_socket() {
        let dir = PathBuf::from(std::env::var("MURAL_TEST_VIDEO_WALLPAPER").unwrap());
        let manifest = MuralManifest::load(&dir).unwrap();
        let output = format!("test-{}", std::process::id());
        let mpv = MpvProcess::spawn(&manifest, &dir, Some(&output)).unwrap();
        let pid = mpv.pid.unwrap();
        assert!(pid.matches("mpv"), "PID is mpv itself");
        assert!(mpv.is_alive());

        let paused = || ipc_request(mpv.socket_path(), &[json!("get_property"), json!("pause")]);
        mpv.set_paused(true).unwrap();
        assert_eq!(paused().unwrap(), json!(true));
        mpv.set_paused(false).unwrap();
        assert_eq!(paused().unwrap(), json!(false));

        // Found again by its socket, as after an app restart.
        let found = MpvProcess::all_running()
            .into_iter()
            .find(|p| p.socket_path() == mpv.socket_path())
            .unwrap();
        assert_eq!(found.pid, Some(pid));
        assert_eq!(found.wallpaper_dir(), Some(dir.clone()));

        found.quit();
        let deadline = Instant::now() + Duration::from_secs(5);
        while pid.matches("mpv") && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(!pid.matches("mpv"), "mpv exited on quit");
        assert!(!mpv.is_alive());
    }

    #[test]
    fn test_find_mpv_no_panic() {
        // Either mpv is found or we get a clear error — either way, no panic
        let _ = find_mpv();
    }
}
