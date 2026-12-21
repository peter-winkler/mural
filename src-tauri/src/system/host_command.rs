//! Launch host-provided tools when Mural is running inside Flatpak.
//!
//! Flatpak applications cannot execute host binaries directly.  Keep this
//! wrapper limited to integrations that are deliberately supplied by the host
//! (linux-wallpaperengine, mpv, systemctl, X11 helpers, steamcmd).
//!
//! Commands run through `flatpak-spawn --host` inherit the *host session's*
//! environment (the Flatpak session helper's), not ours: `.env()` on the
//! returned `Command` only affects `flatpak-spawn` itself. That is what we
//! want — the sandbox's `WAYLAND_DISPLAY`/`DISPLAY` name sandbox-side sockets
//! and would be wrong on the host.
use anyhow::{anyhow, Context, Result};
use std::path::PathBuf;
use std::process::{Command, Stdio};

/// True when running inside a Flatpak sandbox.
pub fn is_flatpak() -> bool {
    std::path::Path::new("/.flatpak-info").exists()
}

pub fn command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    if is_flatpak() {
        let mut command = Command::new("flatpak-spawn");
        command.arg("--host").arg(program);
        command
    } else {
        Command::new(program)
    }
}

/// Locate a host executable on the host's `PATH`.
///
/// Inside Flatpak the result names a host path, which usually does not exist
/// in the sandbox, so it is not checked with `Path::exists`.
pub fn which(program: &str) -> Option<PathBuf> {
    let out = command("which").arg(program).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let path = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
    if path.as_os_str().is_empty() || (!is_flatpak() && !path.exists()) {
        return None;
    }
    Some(path)
}

/// Start `program args` on the host in a new session, detached from Mural so
/// it outlives the app, and return its PID (a host PID under Flatpak, which
/// the sandbox's `/proc` cannot see).
pub fn spawn_detached(program: &str, args: &[String]) -> Result<u32> {
    let script = detached_launch_script(program, args, &session_env_assignments());
    let output = command("sh")
        .args(["-c", &script])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .with_context(|| format!("Failed to start {program}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    stdout.trim().parse().map_err(|_| {
        anyhow!(
            "Failed to start {program}: no PID reported ({:?})",
            stdout.trim()
        )
    })
}

/// `sh -c` script for [`spawn_detached`]. `setsid` runs as a background job of
/// a non-interactive shell, so it is not a process-group leader and execs the
/// program without forking: `$!` is the program's own PID. The job's output
/// goes to /dev/null, so the shell's stdout (the PID) closes when it exits.
fn detached_launch_script(program: &str, args: &[String], env: &str) -> String {
    let words = std::iter::once(program)
        .chain(args.iter().map(String::as_str))
        .map(shell_quote)
        .collect::<Vec<_>>()
        .join(" ");
    format!("{env}setsid {words} </dev/null >/dev/null 2>&1 & echo $!")
}

/// Shell-quote one word for `sh -c`.
pub fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// `VAR=value ` assignments that hand the graphical session to a detached
/// host process started with `sh -c`. Empty inside Flatpak, where the host
/// process already gets the host session's environment and our values (which
/// name sandbox-side sockets) would be wrong.
pub fn session_env_assignments() -> String {
    if is_flatpak() {
        return String::new();
    }
    use std::os::unix::fs::MetadataExt;
    let uid = std::fs::metadata("/proc/self")
        .map(|m| m.uid())
        .unwrap_or(1000);
    let vars = [
        (
            "DISPLAY",
            std::env::var("DISPLAY").unwrap_or_else(|_| ":0".into()),
        ),
        (
            "WAYLAND_DISPLAY",
            std::env::var("WAYLAND_DISPLAY").unwrap_or_else(|_| "wayland-1".into()),
        ),
        (
            "XDG_RUNTIME_DIR",
            std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| format!("/run/user/{uid}")),
        ),
        (
            "HYPRLAND_INSTANCE_SIGNATURE",
            std::env::var("HYPRLAND_INSTANCE_SIGNATURE").unwrap_or_default(),
        ),
    ];
    vars.iter()
        .map(|(k, v)| format!("{k}={} ", shell_quote(v)))
        .collect()
}

/// The host user's config directory (`~/.config`), for files the *host*
/// must find, such as systemd user units. Inside Flatpak `dirs::config_dir()`
/// is the per-app `~/.var/app/<id>/config` instead.
pub fn host_config_dir() -> Option<PathBuf> {
    if is_flatpak() {
        if let Ok(p) = std::env::var("HOST_XDG_CONFIG_HOME") {
            if !p.is_empty() {
                return Some(PathBuf::from(p));
            }
        }
        return dirs::home_dir().map(|h| h.join(".config"));
    }
    dirs::config_dir()
}

/// Host-side Python that opens an ordinary connection to the compositor and
/// execs its arguments with it as `WAYLAND_SOCKET`. Falls back to a plain exec
/// when there is no compositor socket to reach.
const WAYLAND_HANDOFF_PY: &str = "import os,socket,sys\n\
d=os.environ.get('WAYLAND_DISPLAY','wayland-0')\n\
p=d if d.startswith('/') else os.path.join(os.environ.get('XDG_RUNTIME_DIR',''),d)\n\
try:\n s=socket.socket(socket.AF_UNIX);s.connect(p);fd=s.detach();os.set_inheritable(fd,True);os.environ['WAYLAND_SOCKET']=str(fd)\n\
except OSError as e:\n print('mural: no Wayland handoff:',e,file=sys.stderr)\n\
os.execvp(sys.argv[1],sys.argv[1:])\n";

/// Command prefix that starts mural-runtime from a *host* context (a systemd
/// user unit). Native installs exec the binary; Flatpak re-enters the sandbox.
///
/// Flatpak gives sandboxed apps a Wayland security-context socket, on which
/// Hyprland and sway hide wlr-layer-shell, so the wallpaper became an ordinary
/// window. The runtime alone is handed an ordinary host connection instead
/// (`WAYLAND_SOCKET`, passed through by `--socket=inherit-wayland-socket`);
/// the Mural UI keeps the restricted socket.
pub fn runtime_launch_prefix(runtime_path: &str) -> Vec<String> {
    if is_flatpak() {
        let app_id = std::env::var("FLATPAK_ID").unwrap_or_else(|_| "com.mural.app".into());
        flatpak_runtime_launch_prefix(runtime_path, &app_id)
    } else {
        vec![runtime_path.into()]
    }
}

fn flatpak_runtime_launch_prefix(runtime_path: &str, app_id: &str) -> Vec<String> {
    vec![
        "python3".into(),
        "-c".into(),
        WAYLAND_HANDOFF_PY.into(),
        "flatpak".into(),
        "run".into(),
        // The runtime lives in its own Flatpak scope, outside the unit's
        // cgroup: without this, stopping the unit killed only bwrap and left
        // the wallpaper running, so every restart added another one.
        "--die-with-parent".into(),
        "--socket=inherit-wayland-socket".into(),
        format!("--command={runtime_path}"),
        app_id.into(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_can_be_constructed() {
        let _ = command("true");
    }

    #[test]
    fn flatpak_runtime_gets_an_inherited_wayland_connection() {
        let p = flatpak_runtime_launch_prefix("/app/lib/mural/mural-runtime", "com.mural.app");
        assert_eq!(p[0], "python3");
        assert!(p[2].contains("WAYLAND_SOCKET"));
        assert_eq!(
            &p[3..],
            ["flatpak", "run", "--die-with-parent", "--socket=inherit-wayland-socket",
             "--command=/app/lib/mural/mural-runtime", "com.mural.app"]
        );
    }

    #[test]
    fn detached_launch_script_reports_the_program_pid() {
        let script = detached_launch_script("mpv", &["--title=a b".into()], "X='1' ");
        assert_eq!(
            script,
            "X='1' setsid 'mpv' '--title=a b' </dev/null >/dev/null 2>&1 & echo $!"
        );
    }

    #[test]
    fn spawn_detached_returns_the_pid_of_a_new_session() {
        if is_flatpak() {
            return;
        }
        let pid = spawn_detached("sleep", &["30".into()]).unwrap();
        // `setsid` may not have exec'd `sleep` yet; same PID either way.
        let mut stat = String::new();
        for _ in 0..100 {
            stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
            if stat.contains("(sleep)") {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        // `pid (comm) state ppid pgrp session ...`
        let fields: Vec<&str> = stat.rsplit(") ").next().unwrap().split(' ').collect();
        assert!(stat.contains("(sleep)"), "{stat}");
        assert_eq!(fields[3], pid.to_string(), "sleep leads its own session");
        let _ = nix::sys::signal::kill(
            nix::unistd::Pid::from_raw(pid as i32),
            nix::sys::signal::Signal::SIGKILL,
        );
    }

    #[test]
    fn shell_quote_escapes_single_quotes() {
        assert_eq!(shell_quote("a'b"), "'a'\\''b'");
    }

    #[test]
    fn native_env_assignments_are_quoted() {
        if is_flatpak() {
            return;
        }
        let s = session_env_assignments();
        assert!(s.contains("WAYLAND_DISPLAY='"));
        assert!(s.ends_with(' '));
    }

    #[test]
    fn native_runtime_prefix_is_the_binary() {
        if is_flatpak() {
            return;
        }
        assert_eq!(
            runtime_launch_prefix("/x/mural-runtime"),
            vec!["/x/mural-runtime"]
        );
    }
}
