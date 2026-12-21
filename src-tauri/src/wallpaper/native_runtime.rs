//! IPC client for a running `mural-runtime` process.
//!
//! `NativeRuntimeClient` spawns a `mural-runtime` child process, reads the
//! socket path it prints to stdout (`MURAL_SOCKET=...`), and exposes async
//! methods for every IPC command the runtime understands.
//!
//! # Lifecycle
//!
//! ```text
//! NativeRuntimeClient::spawn(wallpaper_dir)
//!   → forks mural-runtime
//!   → reads MURAL_SOCKET=<path> from its stdout
//!   → returns NativeRuntimeClient { socket_path, child }
//!
//! client.socket_path()           → get socket path for send_command()
//! client.child_pid()             → get PID for SIGSTOP/SIGCONT
//! client.kill()                  → force-kill the process
//! ```

use anyhow::{anyhow, bail, Context, Result};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

// ── IPC command builders ──────────────────────────────────────────────────────

/// Build the JSON line for a `set_property` command.
pub(super) fn set_property_json(name: &str, value: &Value) -> String {
    format!(
        "{{\"cmd\":\"set_property\",\"name\":{},\"value\":{}}}",
        serde_json::to_string(name).unwrap(),
        value
    )
}

pub(super) const CMD_RELOAD: &str = r#"{"cmd":"reload"}"#;

// ── Client ────────────────────────────────────────────────────────────────────

/// A handle to a running mural-runtime process.
///
/// The runtime is launched in its own session. A dedicated reaper waits for the
/// direct child, so runtime exits never accumulate as zombies.
pub struct NativeRuntimeClient {
    socket_path: PathBuf,
    pid_path: PathBuf,
}

impl NativeRuntimeClient {
    /// Spawn `mural-runtime` fully detached for the given wallpaper directory.
    ///
    /// Uses a fixed, predictable socket path so Tauri can reconnect across
    /// restarts without needing to read the runtime's stdout.
    pub fn spawn(wallpaper_dir: &Path, output_name: Option<&str>) -> Result<Self> {
        let binary = find_mural_runtime()?;
        let socket_path = runtime_socket_path();
        let pid_path = socket_path.with_extension("pid");

        // Stop any existing runtime at this socket before starting a new one.
        if socket_path.exists() {
            log::info!(
                "[native-runtime] Stopping previous runtime at {}",
                socket_path.display()
            );
            send_stop_sync(&socket_path);
            let deadline = Instant::now() + Duration::from_secs(3);
            while socket_path.exists() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(100));
            }
            let _ = std::fs::remove_file(&socket_path);
            let _ = std::fs::remove_file(&pid_path);
        }

        log::info!(
            "[native-runtime] Spawning {} for '{}' (socket: {})",
            binary.display(),
            wallpaper_dir.display(),
            socket_path.display(),
        );

        // Fully detach via setsid so the wallpaper survives Tauri exiting.
        let mut command = Command::new("setsid");
        command
            .arg(&binary)
            .arg(wallpaper_dir)
            .arg("--socket")
            .arg(&socket_path);
        if let Some(name) = output_name.filter(|name| !name.is_empty()) {
            command.arg("--output").arg(name);
        }
        let mut child = command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .context("Failed to spawn mural-runtime")?;
        let pid = child.id();
        std::thread::spawn(move || match child.wait() {
            Ok(status) => log::info!("[native-runtime] PID {} exited with {}", pid, status),
            Err(e) => log::warn!("[native-runtime] Failed to reap PID {}: {}", pid, e),
        });

        // Wait for the socket file to appear — confirms the runtime is ready.
        let deadline = Instant::now() + Duration::from_secs(10);
        while !socket_path.exists() {
            if Instant::now() > deadline {
                bail!(
                    "Timed out waiting for mural-runtime to start (socket: {})",
                    socket_path.display()
                );
            }
            std::thread::sleep(Duration::from_millis(100));
        }

        log::info!("[native-runtime] Ready at {}", socket_path.display());
        Ok(Self {
            socket_path,
            pid_path,
        })
    }

    /// Build a client that connects to an already-running runtime at the
    /// standard socket path, without spawning a new process.
    pub fn connect() -> Option<Self> {
        let socket_path = runtime_socket_path();
        if socket_path.exists() {
            let pid_path = socket_path.with_extension("pid");
            Some(Self {
                socket_path,
                pid_path,
            })
        } else {
            None
        }
    }

    /// The Unix socket path used to communicate with this runtime instance.
    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    /// Send `{"cmd":"stop"}` over the socket to terminate the runtime gracefully.
    pub fn stop(&self) {
        log::info!("[native-runtime] Sending stop command");
        send_stop_sync(&self.socket_path);
    }

    /// Whether a runtime answers on the socket. A runtime that was killed
    /// leaves its socket file behind, so existence alone is not enough.
    pub fn is_alive(&self) -> bool {
        std::os::unix::net::UnixStream::connect(&self.socket_path).is_ok()
    }

    /// Pause or resume rendering through the runtime's own pause. Works
    /// across Flatpak sandboxes, where the PID file's pid is another
    /// namespace's.
    pub fn set_paused(&self, paused: bool) -> Result<()> {
        use std::io::{BufRead, Write};
        let mut stream = std::os::unix::net::UnixStream::connect(&self.socket_path)
            .context("Failed to connect to mural-runtime socket")?;
        stream.set_read_timeout(Some(Duration::from_secs(2)))?;
        writeln!(stream, "{}", set_paused_request(paused))?;
        let mut reply = String::new();
        std::io::BufReader::new(stream).read_line(&mut reply)?;
        if !reply.contains("\"ok\":true") {
            bail!("mural-runtime refused set_paused: {}", reply.trim());
        }
        Ok(())
    }

    /// Return the OS PID by reading the PID file written by mural-runtime.
    pub fn child_pid(&self) -> Option<u32> {
        std::fs::read_to_string(&self.pid_path)
            .ok()
            .and_then(|s| s.trim().parse().ok())
    }
}

/// The fixed, predictable socket path for mural-runtime.
pub fn runtime_socket_path() -> PathBuf {
    shared_runtime_dir().join("mural-runtime.sock")
}

/// `$XDG_RUNTIME_DIR`, or under Flatpak the per-app directory every sandbox of
/// this app shares, where the autostart service's runtime puts its socket too.
/// The sandbox sees it as `$XDG_RUNTIME_DIR/app/<app id>` with
/// `XDG_RUNTIME_DIR=/run/user/<uid>`, and the host has it at that same path, so
/// host processes (mpv) can put sockets there for the app to reach.
pub(crate) fn shared_runtime_dir() -> PathBuf {
    let xdg =
        std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| format!("/run/user/{}", read_uid()));
    let dir = PathBuf::from(xdg);
    if let Some(app_id) = std::env::var_os("FLATPAK_ID") {
        let shared = dir.join("app").join(app_id);
        if shared.is_dir() {
            return shared;
        }
    }
    dir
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

/// Send a stop command over a Unix socket synchronously (no async runtime needed).
fn set_paused_request(paused: bool) -> String {
    serde_json::json!({ "cmd": "set_paused", "paused": paused }).to_string()
}

fn send_stop_sync(socket_path: &Path) {
    use std::io::Write;
    if let Ok(mut stream) = std::os::unix::net::UnixStream::connect(socket_path) {
        let _ = stream.write_all(b"{\"cmd\":\"stop\"}\n");
        std::thread::sleep(Duration::from_millis(300));
    }
}

// ── Network helpers ───────────────────────────────────────────────────────────

/// Send a single newline-terminated JSON command to the runtime socket and
/// return whether the server replied `{"ok":true}`.
pub(super) async fn send_command(socket_path: &Path, json_line: &str) -> Result<bool> {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::UnixStream;

    let mut stream = UnixStream::connect(socket_path)
        .await
        .context("Failed to connect to mural-runtime socket")?;

    let mut line = json_line.to_string();
    line.push('\n');
    stream.write_all(line.as_bytes()).await?;

    let mut response = String::new();
    BufReader::new(stream).read_line(&mut response).await?;

    let v: Value = serde_json::from_str(response.trim())
        .context("Invalid JSON response from mural-runtime")?;
    Ok(v["ok"].as_bool().unwrap_or(false))
}

/// Locate the `mural-runtime` binary.
///
/// Search order:
/// 1. `MURAL_RUNTIME_PATH` environment variable (for dev overrides)
/// 2. Sibling of the current executable (production install)
/// 3. `<prefix>/lib/mural/mural-runtime` (standard install layout)
/// 4. `mural-runtime` in PATH
pub(crate) fn find_mural_runtime() -> Result<PathBuf> {
    find_mural_runtime_from(std::env::current_exe().ok().as_deref())
}

fn find_mural_runtime_from(exe: Option<&Path>) -> Result<PathBuf> {
    // 1. Explicit env override
    if let Ok(p) = std::env::var("MURAL_RUNTIME_PATH") {
        let path = PathBuf::from(p);
        if path.exists() {
            return Ok(path);
        }
    }

    if let Some(exe) = exe {
        // 2. Sibling of current executable
        let sibling = exe.with_file_name("mural-runtime");
        if sibling.exists() {
            return Ok(sibling);
        }

        // 3. Standard installed layout: <prefix>/lib/mural/mural-runtime.
        if let Some(exe_dir) = exe.parent() {
            if let Ok(installed) = exe_dir.join("../lib/mural/mural-runtime").canonicalize() {
                return Ok(installed);
            }
        }
    }

    // 4. PATH
    if let Ok(out) = Command::new("which").arg("mural-runtime").output() {
        if out.status.success() {
            let path = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim().to_string());
            if path.exists() {
                return Ok(path);
            }
        }
    }

    Err(anyhow!(
        "mural-runtime not found. Set MURAL_RUNTIME_PATH or install it in lib/mural or alongside the app binary."
    ))
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod pause_tests {
    use super::*;

    #[test]
    fn pause_goes_over_the_socket_and_a_dead_socket_is_not_alive() {
        let dir = std::env::temp_dir().join(format!("mural-pause-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let socket_path = dir.join("mural-runtime.sock");
        let _ = std::fs::remove_file(&socket_path);
        let client = NativeRuntimeClient { socket_path: socket_path.clone(), pid_path: dir.join("x.pid") };
        assert!(!client.is_alive());

        let listener = std::os::unix::net::UnixListener::bind(&socket_path).unwrap();
        let server = std::thread::spawn(move || {
            use std::io::{BufRead, Write};
            let (stream, _) = listener.accept().unwrap();
            let mut line = String::new();
            std::io::BufReader::new(stream.try_clone().unwrap()).read_line(&mut line).unwrap();
            (&stream).write_all(b"{\"ok\":true}\n").unwrap();
            line
        });
        client.set_paused(true).unwrap();
        let sent: serde_json::Value = serde_json::from_str(&server.join().unwrap()).unwrap();
        // The runtime's IpcRequest::SetPaused, tagged by "cmd".
        assert_eq!(sent, serde_json::json!({ "cmd": "set_paused", "paused": true }));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn test_set_property_json_string() {
        let j = set_property_json("brightness", &json!("0.8"));
        let v: Value = serde_json::from_str(&j).unwrap();
        assert_eq!(v["cmd"], "set_property");
        assert_eq!(v["name"], "brightness");
        assert_eq!(v["value"], "0.8");
    }

    #[test]
    fn test_set_property_json_number() {
        let j = set_property_json("speed", &json!(1.5));
        let v: Value = serde_json::from_str(&j).unwrap();
        assert_eq!(v["value"], 1.5);
    }

    #[test]
    fn test_find_mural_runtime_installed_layout() {
        let root = std::env::temp_dir().join(format!("mural-runtime-find-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let exe = root.join("bin/mural");
        let runtime = root.join("lib/mural/mural-runtime");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::create_dir_all(runtime.parent().unwrap()).unwrap();
        std::fs::write(&exe, "").unwrap();
        std::fs::write(&runtime, "").unwrap();
        assert_eq!(
            find_mural_runtime_from(Some(&exe)).unwrap(),
            runtime.canonicalize().unwrap()
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn test_find_mural_runtime_env_override() {
        // A path that doesn't exist should not be returned.
        std::env::set_var("MURAL_RUNTIME_PATH", "/nonexistent/mural-runtime");
        let result = find_mural_runtime();
        std::env::remove_var("MURAL_RUNTIME_PATH");
        // Either not found (no binary) or found if running tests with it installed.
        let _ = result; // just verify it doesn't panic
    }

    #[test]
    fn test_cmd_reload_json() {
        let v: Value = serde_json::from_str(CMD_RELOAD).unwrap();
        assert_eq!(v["cmd"], "reload");
    }
}
