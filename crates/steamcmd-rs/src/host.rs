//! Run host binaries (steamcmd, podman) from inside a Flatpak sandbox.
//!
//! Inside Flatpak, programs on the host cannot be executed directly; they are
//! started through `flatpak-spawn --host`, which forwards stdio. Outside
//! Flatpak this is a plain `Command::new`.
use std::ffi::OsStr;
use std::path::Path;
use tokio::process::Command;

fn in_flatpak() -> bool {
    Path::new("/.flatpak-info").exists()
}

/// Command for a host program. `dir` is the working directory on the host.
pub(crate) fn command(program: impl AsRef<OsStr>, dir: Option<&Path>) -> Command {
    if in_flatpak() {
        let mut cmd = Command::new("flatpak-spawn");
        cmd.arg("--host");
        // Terminate the host process if Mural goes away.
        cmd.arg("--watch-bus");
        if let Some(dir) = dir {
            cmd.arg(format!("--directory={}", dir.display()));
        }
        cmd.arg(program);
        cmd
    } else {
        let mut cmd = Command::new(program);
        if let Some(dir) = dir {
            cmd.current_dir(dir);
        }
        cmd
    }
}
