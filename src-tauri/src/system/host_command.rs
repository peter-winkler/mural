//! Launch host-provided tools when Mural is running inside Flatpak.
//!
//! Flatpak applications cannot execute host binaries directly.  Keep this
//! wrapper limited to integrations that are deliberately supplied by the host.
use std::process::Command;

pub fn command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    if std::path::Path::new("/.flatpak-info").exists() {
        let mut command = Command::new("flatpak-spawn");
        command.arg("--host").arg(program);
        command
    } else {
        Command::new(program)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_can_be_constructed() {
        let _ = command("true");
    }
}
