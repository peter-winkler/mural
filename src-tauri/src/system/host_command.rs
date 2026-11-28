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
use std::path::PathBuf;
use std::process::Command;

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

/// Command prefix that starts mural-runtime from a *host* context (a systemd
/// user unit). Native installs exec the binary; Flatpak re-enters the sandbox.
pub fn runtime_launch_prefix(runtime_path: &str) -> Vec<String> {
    if is_flatpak() {
        let app_id = std::env::var("FLATPAK_ID").unwrap_or_else(|_| "com.mural.app".into());
        vec![
            "flatpak".into(),
            "run".into(),
            format!("--command={runtime_path}"),
            app_id,
        ]
    } else {
        vec![runtime_path.into()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_can_be_constructed() {
        let _ = command("true");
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
