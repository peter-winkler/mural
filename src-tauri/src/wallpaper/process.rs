//! Renderer processes Mural tracks by PID.
//!
//! Under Flatpak, host renderers (linux-wallpaperengine, mpv) run in the
//! host's PID namespace: the sandbox's `/proc` cannot see them and `kill(2)`
//! from the sandbox cannot reach them, so they are checked and signalled with
//! host tools through `host_command`.

use anyhow::{anyhow, bail, Result};
use nix::sys::signal::{kill, Signal};
use nix::unistd::Pid;
use std::process::Stdio;
use std::time::Duration;

use crate::system::host_command;

/// A renderer's PID and the namespace it belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RendererPid {
    pub pid: i32,
    /// True for a host PID seen from inside the Flatpak sandbox.
    pub on_host: bool,
}

impl RendererPid {
    /// A process in Mural's own PID namespace.
    pub fn local(pid: i32) -> Self {
        Self {
            pid,
            on_host: false,
        }
    }

    /// A process started or found through `host_command`: a host PID under
    /// Flatpak, a local one otherwise.
    pub fn of_host_command(pid: i32) -> Self {
        Self {
            pid,
            on_host: host_command::is_flatpak(),
        }
    }

    /// Whether the process is alive and its command line still contains
    /// `expected`, so a reused PID is never taken for the renderer. Costs a
    /// host process spawn when `on_host`.
    pub fn matches(&self, expected: &str) -> bool {
        if self.on_host {
            host_command::command("grep")
                .args(["-qaF", "--", expected, &cmdline_path(self.pid)])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false)
        } else {
            std::fs::read(cmdline_path(self.pid))
                .map(|cmdline| String::from_utf8_lossy(&cmdline).contains(expected))
                .unwrap_or(false)
        }
    }

    /// Send `signal` after verifying the command line (see [`Self::matches`]).
    pub fn signal(&self, expected: &str, signal: Signal) -> Result<()> {
        if self.on_host {
            // One host round trip: verify, then signal.
            let status = host_command::command("sh")
                .args(["-c", HOST_SIGNAL_SCRIPT, "sh"])
                .arg(self.pid.to_string())
                .arg(expected)
                .arg(kill_signal_name(signal))
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map_err(|e| anyhow!("Failed to signal host PID {}: {e}", self.pid))?;
            if !status.success() {
                bail!(
                    "Refusing to signal host PID {}: not running or no longer {expected}",
                    self.pid
                );
            }
            return Ok(());
        }
        if !self.matches(expected) {
            bail!(
                "Refusing to signal PID {}: command line no longer matches {expected}",
                self.pid
            );
        }
        kill(Pid::from_raw(self.pid), signal).map_err(|e| anyhow!("Failed to send signal: {}", e))
    }

    /// SIGTERM, then SIGKILL if the process is still there after `grace`.
    pub fn terminate(&self, expected: &str, grace: Duration) {
        if self.signal(expected, Signal::SIGTERM).is_ok() {
            std::thread::sleep(grace);
            if self.matches(expected) {
                let _ = self.signal(expected, Signal::SIGKILL);
            }
        }
    }
}

/// `sh -c` script run on the host: `$1` PID, `$2` expected command-line text,
/// `$3` signal name for `kill -s`.
const HOST_SIGNAL_SCRIPT: &str = r#"grep -qaF -- "$2" "/proc/$1/cmdline" && kill -s "$3" "$1""#;

fn cmdline_path(pid: i32) -> String {
    format!("/proc/{pid}/cmdline")
}

/// `STOP` for `SIGSTOP`: the form `kill -s` accepts in every shell.
fn kill_signal_name(signal: Signal) -> &'static str {
    let name = signal.as_str();
    name.strip_prefix("SIG").unwrap_or(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kill_signal_names_drop_the_sig_prefix() {
        assert_eq!(kill_signal_name(Signal::SIGSTOP), "STOP");
        assert_eq!(kill_signal_name(Signal::SIGCONT), "CONT");
        assert_eq!(kill_signal_name(Signal::SIGTERM), "TERM");
    }

    #[test]
    fn local_pid_matches_only_its_own_command_line() {
        let me = RendererPid::local(std::process::id() as i32);
        let exe = std::env::current_exe().unwrap();
        let name = exe.file_name().unwrap().to_string_lossy().into_owned();
        assert!(me.matches(&name));
        assert!(!me.matches("linux-wallpaperengine-not-this-process"));
        assert!(me
            .signal("linux-wallpaperengine-not-this-process", Signal::SIGCONT)
            .is_err());
    }

    #[test]
    fn host_signal_script_verifies_before_signalling() {
        if host_command::is_flatpak() {
            return;
        }
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let pid = child.id().to_string();
        let run = |expected: &str, signal: &str| {
            std::process::Command::new("sh")
                .args(["-c", HOST_SIGNAL_SCRIPT, "sh", &pid, expected, signal])
                .status()
                .unwrap()
                .success()
        };
        assert!(!run("linux-wallpaperengine", "KILL"));
        assert!(
            child.try_wait().unwrap().is_none(),
            "wrong name: not signalled"
        );
        assert!(run("sleep", "KILL"));
        assert!(child.wait().is_ok());
    }
}
