//! Read-only prerequisite checker for the optional wallpiper renderer.
//!
//! [wallpiper](https://github.com/ejalxndr/wallpiper) runs the real
//! Wallpaper Engine (Steam app 431960) under Proton and shows it through a
//! per-desktop portal. Mural does not use it yet; this module only reports
//! whether the host could run it. Nothing is started, installed or written.
//!
//! The probes mirror wallpiper's own resolution (`protocol/steam_paths.c`,
//! `protocol/paths.c`, `programs/wallpiperd/portal.c`) so a green checklist
//! means wallpiperd would resolve the same paths.
//!
//! # Locating wallpiper
//!
//! `wallpiperd` and `wallpiperctl` are searched for in this order:
//!
//! 1. `$MURAL_WALLPIPER_DIR` (e.g. a wallpiper checkout's `build/release`),
//! 2. `PATH`,
//! 3. `~/.local/lib/wallpiper` (wallpiper's `make install-wallpiperd`),
//! 4. `/usr/lib/wallpiper`, `/usr/local/lib/wallpiper`.
//!
//! Inside Flatpak the binaries and portal are looked up on the host via
//! `flatpak-spawn --host`.

use serde::Serialize;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::system::host_command;

/// Steam app id of Wallpaper Engine.
pub const WALLPAPER_ENGINE_APP_ID: &str = "431960";

/// Overrides the directory searched first for `wallpiperd`/`wallpiperctl`.
pub const WALLPIPER_DIR_ENV: &str = "MURAL_WALLPIPER_DIR";

/// Portals wallpiper ships (`WALLPIPER_PORTAL` values).
const KNOWN_PORTALS: &[&str] = &["hyprland", "sway", "cosmic", "i3", "gnome", "kde"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CheckStatus {
    Ok,
    Warn,
    Fail,
    Info,
}

#[derive(Debug, Clone, Serialize)]
pub struct WallpiperCheck {
    pub id: String,
    pub label: String,
    pub status: CheckStatus,
    pub detail: String,
    pub hint: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct WallpiperStatus {
    pub ready: bool,
    pub checks: Vec<WallpiperCheck>,
}

impl WallpiperStatus {
    fn from_checks(checks: Vec<WallpiperCheck>) -> Self {
        let ready = !checks.iter().any(|c| c.status == CheckStatus::Fail);
        Self { ready, checks }
    }
}

fn check(
    id: &str,
    label: &str,
    status: CheckStatus,
    detail: impl Into<String>,
    hint: Option<&str>,
) -> WallpiperCheck {
    WallpiperCheck {
        id: id.to_string(),
        label: label.to_string(),
        status,
        detail: detail.into(),
        hint: hint.map(str::to_string),
    }
}

/// Everything the probes read from the outside world.
pub struct ProbeContext {
    env: HashMap<String, String>,
    home: Option<PathBuf>,
    /// Prefix for hard-coded system paths (`/usr/lib`, `/dev/dri`, `/tmp`).
    root: PathBuf,
    /// Resolve binaries and desktop integration on the host.
    flatpak: bool,
}

impl ProbeContext {
    pub fn from_process() -> Self {
        let env: HashMap<String, String> = std::env::vars().collect();
        // wallpiper resolves home from $HOME only (wp_home_dir).
        let home = env.get("HOME").filter(|h| !h.is_empty()).map(PathBuf::from);
        Self {
            env,
            home,
            root: PathBuf::from("/"),
            flatpak: host_command::is_flatpak(),
        }
    }

    /// Non-empty environment value (wallpiper ignores empty overrides).
    fn var(&self, name: &str) -> Option<&str> {
        self.env
            .get(name)
            .map(String::as_str)
            .filter(|v| !v.is_empty())
    }

    fn sys(&self, abs: &str) -> PathBuf {
        self.root.join(abs.trim_start_matches('/'))
    }

    fn host_test(&self, flag: &str, path: &Path) -> bool {
        host_command::command("test")
            .arg(flag)
            .arg(path)
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }

    fn is_executable(&self, path: &Path) -> bool {
        if self.flatpak {
            return self.host_test("-x", path);
        }
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path)
            .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    }

    /// Directory check for paths outside the Steam tree (desktop integration).
    fn host_is_dir(&self, path: &Path) -> bool {
        if self.flatpak {
            return self.host_test("-d", path);
        }
        path.is_dir()
    }

    /// Resolve symlinks like wallpiperd's `readlink("/proc/self/exe")`.
    fn canonical(&self, path: &Path) -> PathBuf {
        if self.flatpak {
            if let Ok(out) = host_command::command("readlink")
                .arg("-f")
                .arg(path)
                .output()
            {
                let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if out.status.success() && !s.is_empty() {
                    return PathBuf::from(s);
                }
            }
            return path.to_path_buf();
        }
        std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
    }

    fn which(&self, program: &str) -> Option<PathBuf> {
        if self.flatpak {
            return host_command::which(program);
        }
        self.var("PATH")?
            .split(':')
            .filter(|d| !d.is_empty())
            .map(|d| Path::new(d).join(program))
            .find(|p| self.is_executable(p))
    }
}

pub fn check_prerequisites() -> WallpiperStatus {
    check_with(&ProbeContext::from_process())
}

pub fn check_with(ctx: &ProbeContext) -> WallpiperStatus {
    let mut checks = Vec::new();

    let (binaries_check, install_dir) = check_binaries(ctx);
    checks.push(binaries_check);
    checks.push(check_portal(ctx, install_dir.as_deref()));

    let (steam_check, steam_root) = check_steam_root(ctx);
    checks.push(steam_check);
    match steam_root {
        Some(root) => {
            checks.push(check_wallpaper_engine(ctx, &root));
            checks.push(check_we_install(ctx, &root));
            checks.push(check_proton(ctx, &root));
            checks.push(check_prefix(&root));
        }
        None => {
            let skipped = "Not checked: no Steam root";
            checks.push(check(
                "wallpaper_engine",
                "Wallpaper Engine",
                CheckStatus::Fail,
                skipped,
                None,
            ));
            checks.push(check(
                "we_install",
                "Wallpaper Engine install state",
                CheckStatus::Info,
                skipped,
                None,
            ));
            let proton = check_proton_override_only(ctx);
            checks.push(proton);
            checks.push(check(
                "prefix",
                "Proton prefix",
                CheckStatus::Info,
                skipped,
                None,
            ));
        }
    }
    checks.push(check_render_node(ctx));
    checks.push(check_daemon(ctx));

    WallpiperStatus::from_checks(checks)
}

// ---------------------------------------------------------------------------
// Binaries
// ---------------------------------------------------------------------------

fn binary_search_dirs(ctx: &ProbeContext) -> Vec<(PathBuf, &'static str)> {
    let mut dirs = Vec::new();
    if let Some(dir) = ctx.var(WALLPIPER_DIR_ENV) {
        dirs.push((PathBuf::from(dir), WALLPIPER_DIR_ENV));
    }
    if let Some(home) = &ctx.home {
        dirs.push((home.join(".local/lib/wallpiper"), "~/.local/lib/wallpiper"));
    }
    dirs.push((ctx.sys("/usr/lib/wallpiper"), "/usr/lib/wallpiper"));
    dirs.push((
        ctx.sys("/usr/local/lib/wallpiper"),
        "/usr/local/lib/wallpiper",
    ));
    dirs
}

fn find_binary(ctx: &ProbeContext, name: &str) -> Option<(PathBuf, &'static str)> {
    let dirs = binary_search_dirs(ctx);
    let mut iter = dirs.iter();
    // MURAL_WALLPIPER_DIR wins over PATH.
    if ctx.var(WALLPIPER_DIR_ENV).is_some() {
        let (dir, source) = iter.next()?;
        let path = dir.join(name);
        if ctx.is_executable(&path) {
            return Some((path, source));
        }
    }
    if let Some(path) = ctx.which(name) {
        return Some((path, "PATH"));
    }
    iter.map(|(dir, source)| (dir.join(name), *source))
        .find(|(path, _)| ctx.is_executable(path))
}

const BINARIES_HINT: &str = "Build wallpiper and run `make install-wallpiperd` (installs to \
~/.local/lib/wallpiper), or set MURAL_WALLPIPER_DIR to its build/release directory.";

fn check_binaries(ctx: &ProbeContext) -> (WallpiperCheck, Option<PathBuf>) {
    let daemon = find_binary(ctx, "wallpiperd");
    let ctl = find_binary(ctx, "wallpiperctl");

    // wallpiperd spawns portals from the directory of its resolved executable
    // (portal.c wp_portal_spawn_strategy + steam_paths.c wp_install_dir).
    let install_dir = daemon
        .as_ref()
        .and_then(|(p, _)| ctx.canonical(p).parent().map(Path::to_path_buf));

    let describe = |name: &str, found: &Option<(PathBuf, &str)>| match found {
        Some((path, source)) => format!("{name}: {} (via {source})", path.display()),
        None => format!("{name}: not found"),
    };
    let mut detail = format!(
        "{}; {}",
        describe("wallpiperd", &daemon),
        describe("wallpiperctl", &ctl)
    );
    if let Some(dir) = &install_dir {
        detail.push_str(&format!("; install dir: {}", dir.display()));
    }
    if daemon.is_none() || ctl.is_none() {
        let searched: Vec<String> = std::iter::once("PATH".to_string())
            .chain(
                binary_search_dirs(ctx)
                    .iter()
                    .map(|(d, _)| d.display().to_string()),
            )
            .collect();
        detail.push_str(&format!("; searched {}", searched.join(", ")));
        return (
            check(
                "binaries",
                "wallpiper binaries",
                CheckStatus::Fail,
                detail,
                Some(BINARIES_HINT),
            ),
            install_dir,
        );
    }
    (
        check(
            "binaries",
            "wallpiper binaries",
            CheckStatus::Ok,
            detail,
            None,
        ),
        install_dir,
    )
}

// ---------------------------------------------------------------------------
// Desktop / portal
// ---------------------------------------------------------------------------

/// Which portal wallpiper would use, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedPortal {
    pub name: String,
    /// True when taken from `WALLPIPER_PORTAL`; false when inferred.
    pub explicit: bool,
    pub source: String,
}

/// wallpiperd has no auto-detection: it requires `WALLPIPER_PORTAL`
/// (steam_paths.c wp_portal_name). Without it, infer the portal from the
/// session the same way each portal connects to its compositor.
pub fn detect_portal(ctx: &ProbeContext) -> Option<DetectedPortal> {
    if let Some(name) = ctx.var("WALLPIPER_PORTAL") {
        return Some(DetectedPortal {
            name: name.to_string(),
            explicit: true,
            source: format!("WALLPIPER_PORTAL={name}"),
        });
    }
    let inferred = |name: &str, source: &str| {
        Some(DetectedPortal {
            name: name.to_string(),
            explicit: false,
            source: source.to_string(),
        })
    };
    if ctx.var("HYPRLAND_INSTANCE_SIGNATURE").is_some() {
        return inferred("hyprland", "HYPRLAND_INSTANCE_SIGNATURE");
    }
    if ctx.var("SWAYSOCK").is_some() {
        return inferred("sway", "SWAYSOCK");
    }
    let desktops: Vec<String> = ctx
        .var("XDG_CURRENT_DESKTOP")
        .unwrap_or("")
        .split(':')
        .map(|d| d.trim().to_ascii_lowercase())
        .collect();
    let has = |needle: &str| desktops.iter().any(|d| d == needle);
    if has("hyprland") {
        return inferred("hyprland", "XDG_CURRENT_DESKTOP=Hyprland");
    }
    if has("sway") {
        return inferred("sway", "XDG_CURRENT_DESKTOP=sway");
    }
    if has("cosmic") {
        return inferred("cosmic", "XDG_CURRENT_DESKTOP=COSMIC");
    }
    if has("gnome") {
        return inferred("gnome", "XDG_CURRENT_DESKTOP=GNOME");
    }
    if has("kde") {
        return inferred("kde", "XDG_CURRENT_DESKTOP=KDE");
    }
    // The i3 portal talks X11 (xcb) directly.
    if (has("i3") || ctx.var("I3SOCK").is_some()) && ctx.var("DISPLAY").is_some() {
        return inferred("i3", "i3 on X11 (I3SOCK/XDG_CURRENT_DESKTOP, DISPLAY)");
    }
    None
}

fn portal_doc(name: &str) -> &'static str {
    match name {
        "hyprland" => "docs/HYPRLAND.md",
        "sway" => "docs/SWAY.md",
        "cosmic" => "docs/COSMIC.md",
        "i3" => "docs/I3WM.md",
        "gnome" => "docs/MUTTER.md",
        "kde" => "docs/PLASMA.md",
        _ => "README.md",
    }
}

fn data_home(ctx: &ProbeContext) -> Option<PathBuf> {
    ctx.var("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| ctx.home.as_ref().map(|h| h.join(".local/share")))
}

fn check_portal(ctx: &ProbeContext, install_dir: Option<&Path>) -> WallpiperCheck {
    const ID: &str = "portal";
    const LABEL: &str = "Desktop portal";
    let Some(portal) = detect_portal(ctx) else {
        let desktop = ctx.var("XDG_CURRENT_DESKTOP").unwrap_or("unset");
        return check(
            ID,
            LABEL,
            CheckStatus::Fail,
            format!("Unsupported desktop (XDG_CURRENT_DESKTOP={desktop})"),
            Some("wallpiper supports Hyprland, Sway, COSMIC, i3 (X11), GNOME and KDE Plasma. \
                  Set WALLPIPER_PORTAL to one of hyprland, sway, cosmic, i3, gnome, kde to override."),
        );
    };
    let name = portal.name.as_str();
    let mut detail = format!("portal: {name} ({})", portal.source);
    if !portal.explicit {
        detail.push_str(&format!(
            "; wallpiperd needs WALLPIPER_PORTAL={name} set when launched"
        ));
    }

    // gnome and kde are externally managed: wallpiperd waits for their ctl
    // socket instead of spawning a binary (portal.c wp_portal_spawn_strategy).
    if name == "gnome" || name == "kde" {
        let (candidates, hint) = if name == "gnome" {
            (
                data_home(ctx)
                    .map(|d| d.join("gnome-shell/extensions/wallpiper-gnome@wallpiper.dev"))
                    .into_iter()
                    .collect::<Vec<_>>(),
                "Run `make install-gnome` in the wallpiper checkout (docs/MUTTER.md), log out and \
                 back in, then make sure the wallpiper-gnome@wallpiper.dev extension is enabled.",
            )
        } else {
            let mut c: Vec<PathBuf> = data_home(ctx)
                .map(|d| d.join("plasma/wallpapers/dev.wallpiper.kde"))
                .into_iter()
                .collect();
            c.push(ctx.sys("/usr/share/plasma/wallpapers/dev.wallpiper.kde"));
            (
                c,
                "Run `make install-kde` in the wallpiper checkout (docs/PLASMA.md), then System \
                 Settings → Wallpaper → Wallpaper type → Wallpiper.",
            )
        };
        return match candidates.iter().find(|p| ctx.host_is_dir(p)) {
            Some(found) => check(
                ID,
                LABEL,
                CheckStatus::Ok,
                format!(
                    "{detail}; integration installed at {} (enabled state not checked)",
                    found.display()
                ),
                None,
            ),
            None => check(
                ID,
                LABEL,
                CheckStatus::Warn,
                format!("{detail}; desktop integration not found"),
                Some(hint),
            ),
        };
    }

    let Some(dir) = install_dir else {
        return check(
            ID,
            LABEL,
            CheckStatus::Warn,
            format!("{detail}; portal binary not checked because wallpiperd was not found"),
            None,
        );
    };
    let binary = dir.join(format!("wallpiper-portal-{name}"));
    if ctx.is_executable(&binary) {
        let detail = format!("{detail}; {}", binary.display());
        // The hyprland portal locates the compositor socket from
        // $XDG_RUNTIME_DIR/hypr/$HYPRLAND_INSTANCE_SIGNATURE (hyprland main.c).
        if name == "hyprland" && ctx.var("HYPRLAND_INSTANCE_SIGNATURE").is_none() {
            return check(
                ID,
                LABEL,
                CheckStatus::Warn,
                format!("{detail}; HYPRLAND_INSTANCE_SIGNATURE is not set"),
                Some("The hyprland portal needs HYPRLAND_INSTANCE_SIGNATURE to reach the compositor; \
                      start Mural from inside the Hyprland session."),
            );
        }
        return check(ID, LABEL, CheckStatus::Ok, detail, None);
    }
    let hint = if KNOWN_PORTALS.contains(&name) {
        format!(
            "Build the {name} portal (wallpiper {}) so wallpiper-portal-{name} sits next to wallpiperd.",
            portal_doc(name)
        )
    } else {
        format!(
            "Unknown portal {name:?}; WALLPIPER_PORTAL must be one of {}.",
            KNOWN_PORTALS.join(", ")
        )
    };
    WallpiperCheck {
        hint: Some(hint),
        ..check(
            ID,
            LABEL,
            CheckStatus::Fail,
            format!("{detail}; missing {}", binary.display()),
            None,
        )
    }
}

// ---------------------------------------------------------------------------
// Steam
// ---------------------------------------------------------------------------

/// Steam root candidates in wallpiper's order (steam_paths.c wp_steam_root).
///
/// Deliberately not `mural_steam::steam_root`: this diagnoses what the
/// wallpiper daemon (a separate C program) will find, so it mirrors that
/// program's search, overrides included, rather than Mural's own.
fn steam_root_candidates(ctx: &ProbeContext) -> Vec<PathBuf> {
    let Some(home) = &ctx.home else {
        return Vec::new();
    };
    vec![
        home.join(".local/share/Steam"),
        home.join(".steam/steam"),
        home.join(".steam/root"),
        home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"),
    ]
}

fn check_steam_root(ctx: &ProbeContext) -> (WallpiperCheck, Option<PathBuf>) {
    const ID: &str = "steam_root";
    const LABEL: &str = "Steam library root";
    if let Some(root) = ctx.var("WALLPIPER_STEAM_ROOT") {
        let root = PathBuf::from(root);
        // wallpiper accepts the override unchecked; report if it is bogus.
        let status = if root.is_dir() {
            CheckStatus::Ok
        } else {
            CheckStatus::Fail
        };
        let detail = format!("{} (WALLPIPER_STEAM_ROOT)", root.display());
        let hint = (status == CheckStatus::Fail)
            .then_some("WALLPIPER_STEAM_ROOT does not name a directory.");
        return (
            check(ID, LABEL, status, detail, hint),
            Some(root).filter(|r| r.is_dir()),
        );
    }
    let candidates = steam_root_candidates(ctx);
    if let Some(root) = candidates.iter().find(|p| p.is_dir()) {
        return (
            check(ID, LABEL, CheckStatus::Ok, root.display().to_string(), None),
            Some(root.clone()),
        );
    }
    let checked: Vec<String> = candidates.iter().map(|p| p.display().to_string()).collect();
    let mut hint = String::from("Install Steam, or set WALLPIPER_STEAM_ROOT to its path.");
    if ctx.flatpak {
        hint.push_str(
            " Inside Flatpak only ~/.local/share/Steam and ~/.steam are visible to Mural.",
        );
    }
    let detail = if checked.is_empty() {
        "HOME is not set".to_string()
    } else {
        format!("not found (checked {})", checked.join(", "))
    };
    (
        WallpiperCheck {
            hint: Some(hint),
            ..check(ID, LABEL, CheckStatus::Fail, detail, None)
        },
        None,
    )
}

/// Extract `"path"` values from a `libraryfolders.vdf`.
pub fn parse_library_folders(vdf: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for line in vdf.lines() {
        let tokens = quoted_tokens(line);
        if tokens.len() >= 2 && tokens[0].eq_ignore_ascii_case("path") {
            out.push(PathBuf::from(&tokens[1]));
        }
    }
    out
}

fn quoted_tokens(line: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c != '"' {
            continue;
        }
        let mut token = String::new();
        while let Some(c) = chars.next() {
            match c {
                '\\' => {
                    if let Some(escaped) = chars.next() {
                        token.push(escaped);
                    }
                }
                '"' => break,
                _ => token.push(c),
            }
        }
        tokens.push(token);
    }
    tokens
}

fn library_folders(root: &Path) -> Vec<PathBuf> {
    let mut libs = vec![root.to_path_buf()];
    if let Ok(vdf) = std::fs::read_to_string(root.join("steamapps/libraryfolders.vdf")) {
        for lib in parse_library_folders(&vdf) {
            let same = |a: &Path, b: &Path| {
                a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(x), Ok(y)) if x == y)
            };
            if !libs.iter().any(|l| same(l, &lib)) {
                libs.push(lib);
            }
        }
    }
    libs
}

fn we_exe_in(lib: &Path) -> PathBuf {
    lib.join("steamapps/common/wallpaper_engine/wallpaper64.exe")
}

fn check_wallpaper_engine(ctx: &ProbeContext, root: &Path) -> WallpiperCheck {
    const ID: &str = "wallpaper_engine";
    const LABEL: &str = "Wallpaper Engine";
    const INSTALL_HINT: &str = "Install Wallpaper Engine (Steam app 431960) in Steam. wallpiper \
recommends a clean install that has never been launched through Proton.";
    if let Some(exe) = ctx.var("WALLPIPER_WE_EXE") {
        let exe = PathBuf::from(exe);
        return if exe.is_file() {
            check(
                ID,
                LABEL,
                CheckStatus::Ok,
                format!("{} (WALLPIPER_WE_EXE)", exe.display()),
                None,
            )
        } else {
            check(
                ID,
                LABEL,
                CheckStatus::Fail,
                format!("{} (WALLPIPER_WE_EXE) is not a file", exe.display()),
                Some("Point WALLPIPER_WE_EXE at wallpaper64.exe."),
            )
        };
    }
    // wallpiper only looks under the Steam root (steam_paths.c wp_we_exe).
    let default = we_exe_in(root);
    if default.is_file() {
        return check(
            ID,
            LABEL,
            CheckStatus::Ok,
            default.display().to_string(),
            None,
        );
    }
    let libs = library_folders(root);
    if let Some(exe) = libs
        .iter()
        .skip(1)
        .map(|l| we_exe_in(l))
        .find(|p| p.is_file())
    {
        return WallpiperCheck {
            hint: Some(format!(
                "wallpiper only looks under the Steam root; set WALLPIPER_WE_EXE={}",
                exe.display()
            )),
            ..check(
                ID,
                LABEL,
                CheckStatus::Warn,
                format!(
                    "found {} outside the Steam root ({} missing)",
                    exe.display(),
                    default.display()
                ),
                None,
            )
        };
    }
    let searched: Vec<String> = libs.iter().map(|l| l.display().to_string()).collect();
    check(
        ID,
        LABEL,
        CheckStatus::Fail,
        format!(
            "wallpaper64.exe not found in Steam libraries: {}",
            searched.join(", ")
        ),
        Some(INSTALL_HINT),
    )
}

// ---------------------------------------------------------------------------
// Wallpaper Engine install state
// ---------------------------------------------------------------------------

/// Files under `install/distribution/` whose installed copy is older. Wallpaper
/// Engine's own launcher syncs `distribution/` into the install folder; wallpiper
/// starts wallpaper64.exe directly, and (as released) only copies files that are
/// missing, so leftovers from an earlier install are never replaced.
fn stale_distribution_files(install: &Path) -> Vec<PathBuf> {
    fn secs(t: std::time::SystemTime) -> u64 {
        t.duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    }
    fn walk(src: &Path, dst: &Path, rel: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(src) else {
            return;
        };
        for e in entries.flatten() {
            let name = e.file_name();
            if name == "config.json" {
                continue;
            }
            let (s, d, r) = (e.path(), dst.join(&name), rel.join(&name));
            let Ok(meta) = std::fs::symlink_metadata(&s) else {
                continue;
            };
            if meta.is_dir() {
                walk(&s, &d, &r, out);
            } else if meta.is_file() {
                let newer = match (
                    meta.modified(),
                    std::fs::metadata(&d).and_then(|m| m.modified()),
                ) {
                    // Whole seconds, like wallpiper's st_mtime compare: copies
                    // made by Steam keep timestamps rounded to microseconds.
                    (Ok(src_t), Ok(dst_t)) => secs(src_t) > secs(dst_t),
                    _ => false, // missing files are copied by every wallpiper
                };
                if newer {
                    out.push(r);
                }
            }
        }
    }
    let mut out = Vec::new();
    walk(
        &install.join("distribution"),
        install,
        Path::new(""),
        &mut out,
    );
    out.sort();
    out
}

/// PE machine type of a Windows binary (0x14c = i386, 0x8664 = x86-64).
fn pe_machine(path: &Path) -> Option<u16> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    let mut buf = [0u8; 4];
    f.seek(SeekFrom::Start(0x3c)).ok()?;
    f.read_exact(&mut buf).ok()?;
    let pe = u32::from_le_bytes(buf) as u64;
    let mut sig = [0u8; 6];
    f.seek(SeekFrom::Start(pe)).ok()?;
    f.read_exact(&mut sig).ok()?;
    (&sig[..4] == b"PE\0\0").then(|| u16::from_le_bytes([sig[4], sig[5]]))
}

fn check_we_install(ctx: &ProbeContext, root: &Path) -> WallpiperCheck {
    const ID: &str = "we_install";
    const LABEL: &str = "Wallpaper Engine install state";
    let exe = ctx
        .var("WALLPIPER_WE_EXE")
        .map(PathBuf::from)
        .unwrap_or_else(|| we_exe_in(root));
    let Some(install) = exe.parent().filter(|d| d.is_dir()) else {
        return check(
            ID,
            LABEL,
            CheckStatus::Info,
            "Not checked: no install folder",
            None,
        );
    };

    let mut problems = Vec::new();
    let mut hints = Vec::new();
    let cef = install.join("bin/libcef.dll");
    if pe_machine(&cef) == Some(0x14c) {
        problems.push(format!(
            "{} is 32-bit; the 64-bit web renderer cannot load it, so web wallpapers stay black",
            cef.display()
        ));
    }
    let stale = stale_distribution_files(install);
    if !stale.is_empty() {
        let shown: Vec<String> = stale
            .iter()
            .take(5)
            .map(|p| p.display().to_string())
            .collect();
        problems.push(format!(
            "{} file(s) older than their copy in distribution/ (e.g. {}{})",
            stale.len(),
            shown.join(", "),
            if stale.len() > 5 { ", …" } else { "" }
        ));
        hints.push(format!(
            "Copy {}/distribution/ over {} (what Wallpaper Engine's own launcher does), \
or use a wallpiper build that replaces outdated files.",
            install.display(),
            install.display()
        ));
    }

    let config = std::fs::read_to_string(install.join("config.json"))
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok());
    let user = config
        .as_ref()
        .and_then(|c| c.pointer("/steamuser/general/user"));
    if let Some(user) = user {
        if user.get("hasshownwelcomedialog").and_then(|v| v.as_bool()) == Some(false) {
            problems.push(
                "the first-run welcome dialog has not been dismissed; it opens over the desktop"
                    .into(),
            );
            hints.push(
                "Set steamuser.general.user.hasshownwelcomedialog to true in config.json.".into(),
            );
        }
        if user.get("safemode").and_then(|v| v.as_bool()) == Some(true) {
            problems.push("safe mode is on (set after unclean exits; reduces quality)".into());
            hints.push("Set steamuser.general.user.safemode to false in config.json.".into());
        }
    }

    if problems.is_empty() {
        return check(
            ID,
            LABEL,
            CheckStatus::Ok,
            format!("{} is up to date", install.display()),
            None,
        );
    }
    WallpiperCheck {
        hint: (!hints.is_empty()).then(|| hints.join(" ")),
        ..check(ID, LABEL, CheckStatus::Warn, problems.join("; "), None)
    }
}

// ---------------------------------------------------------------------------
// Proton
// ---------------------------------------------------------------------------

/// wallpiper's `natural_compare` (steam_paths.c): digit runs compare by value,
/// everything else bytewise.
pub fn natural_compare(a: &str, b: &str) -> Ordering {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        if a[i].is_ascii_digit() && b[j].is_ascii_digit() {
            let (si, sj) = (i, j);
            while i < a.len() && a[i].is_ascii_digit() {
                i += 1;
            }
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            let mut da = &a[si..i];
            let mut db = &b[sj..j];
            while da.len() > 1 && da[0] == b'0' {
                da = &da[1..];
            }
            while db.len() > 1 && db[0] == b'0' {
                db = &db[1..];
            }
            let ord = da.len().cmp(&db.len()).then_with(|| da.cmp(db));
            if ord != Ordering::Equal {
                return ord;
            }
        } else {
            if a[i] != b[j] {
                return a[i].cmp(&b[j]);
            }
            i += 1;
            j += 1;
        }
    }
    a[i..].len().min(1).cmp(&b[j..].len().min(1))
}

/// Proton builds wallpiper considers, best first (steam_paths.c
/// wp_proton_bin + scan_proton_candidates): every non-dot directory under
/// `compatibilitytools.d` and `steamapps/common` of the Steam root that holds
/// a regular `proton` file, sorted by full path in descending natural order.
pub fn proton_candidates(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for dir in [
        root.join("compatibilitytools.d"),
        root.join("steamapps/common"),
    ] {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let proton = dir.join(entry.file_name()).join("proton");
            if proton.is_file() {
                found.push(proton);
            }
        }
    }
    found.sort_by(|a, b| natural_compare(&b.to_string_lossy(), &a.to_string_lossy()));
    found
}

fn wine_beside(proton: &Path) -> Option<PathBuf> {
    let wine = proton.parent()?.join("files/bin/wine");
    wine.is_file().then_some(wine)
}

const PROTON_LABEL: &str = "Proton";

fn proton_override_check(proton: &Path) -> WallpiperCheck {
    let detail = format!("{} (WALLPIPER_PROTON_BIN)", proton.display());
    if !proton.is_file() {
        return check(
            "proton",
            PROTON_LABEL,
            CheckStatus::Fail,
            format!("{detail} is not a file"),
            Some("Point WALLPIPER_PROTON_BIN at a proton script."),
        );
    }
    finish_proton_check(proton, detail)
}

fn finish_proton_check(proton: &Path, detail: String) -> WallpiperCheck {
    // wallpiperctl's Wallpaper Engine control needs the Proton build's wine
    // (steam_paths.c wp_wine_bin, wallpiperctl/we_control.c).
    if wine_beside(proton).is_none() {
        return WallpiperCheck {
            hint: Some("wallpiperctl needs <proton dir>/files/bin/wine; set WALLPIPER_WINE_BIN or pick a different Proton.".into()),
            ..check("proton", PROTON_LABEL, CheckStatus::Warn, format!("{detail}; files/bin/wine missing"), None)
        };
    }
    check("proton", PROTON_LABEL, CheckStatus::Ok, detail, None)
}

fn check_proton_override_only(ctx: &ProbeContext) -> WallpiperCheck {
    match ctx.var("WALLPIPER_PROTON_BIN") {
        Some(p) => proton_override_check(Path::new(p)),
        None => check(
            "proton",
            PROTON_LABEL,
            CheckStatus::Fail,
            "Not checked: no Steam root",
            None,
        ),
    }
}

fn check_proton(ctx: &ProbeContext, root: &Path) -> WallpiperCheck {
    if let Some(p) = ctx.var("WALLPIPER_PROTON_BIN") {
        return proton_override_check(Path::new(p));
    }
    let found = proton_candidates(root);
    let Some(pick) = found.first() else {
        return check(
            "proton",
            PROTON_LABEL,
            CheckStatus::Fail,
            format!(
                "no proton under {} or {}",
                root.join("compatibilitytools.d").display(),
                root.join("steamapps/common").display()
            ),
            Some("Install Proton through Steam (or GE-Proton into compatibilitytools.d), or set WALLPIPER_PROTON_BIN."),
        );
    };
    let names: Vec<String> = found.iter().map(|p| p.display().to_string()).collect();
    let detail = format!(
        "wallpiper would use {}; found {}: {}",
        pick.display(),
        found.len(),
        names.join(", ")
    );
    finish_proton_check(pick, detail)
}

fn check_prefix(root: &Path) -> WallpiperCheck {
    // steam_paths.c wp_compatdata_dir.
    let prefix = root
        .join("steamapps/compatdata")
        .join(WALLPAPER_ENGINE_APP_ID);
    if prefix.is_dir() {
        check(
            "prefix",
            "Proton prefix",
            CheckStatus::Ok,
            prefix.display().to_string(),
            None,
        )
    } else {
        check(
            "prefix",
            "Proton prefix",
            CheckStatus::Info,
            format!(
                "{} does not exist yet; it is created on first run",
                prefix.display()
            ),
            None,
        )
    }
}

// ---------------------------------------------------------------------------
// GPU and daemon
// ---------------------------------------------------------------------------

fn check_render_node(ctx: &ProbeContext) -> WallpiperCheck {
    const ID: &str = "render_node";
    const LABEL: &str = "GPU render node";
    let dri = ctx.sys("/dev/dri");
    let mut nodes: Vec<PathBuf> = std::fs::read_dir(&dri)
        .map(|entries| {
            entries
                .flatten()
                .filter(|e| e.file_name().to_string_lossy().starts_with("renderD"))
                .map(|e| e.path())
                .collect()
        })
        .unwrap_or_default();
    nodes.sort();
    if nodes.is_empty() {
        return check(
            ID,
            LABEL,
            CheckStatus::Fail,
            format!("no renderD* node in {}", dri.display()),
            Some("Wallpaper Engine needs a GPU render node; check your graphics driver."),
        );
    }
    let (open, closed): (Vec<_>, Vec<_>) =
        nodes.iter().partition(|p| std::fs::File::open(p).is_ok());
    if open.is_empty() {
        let names: Vec<String> = closed.iter().map(|p| p.display().to_string()).collect();
        return check(
            ID,
            LABEL,
            CheckStatus::Fail,
            format!("cannot open {}", names.join(", ")),
            Some("Add your user to the render group, or grant the device to the sandbox."),
        );
    }
    let names: Vec<String> = open.iter().map(|p| p.display().to_string()).collect();
    let mut detail = format!("readable: {}", names.join(", "));
    if let Some(node) = ctx.var("WALLPIPER_CAPTURE_RENDER_NODE") {
        detail.push_str(&format!("; WALLPIPER_CAPTURE_RENDER_NODE={node}"));
    }
    check(ID, LABEL, CheckStatus::Ok, detail, None)
}

/// paths.c wp_temp_dir + wp_daemon_ctl_socket_path.
fn daemon_socket_path(ctx: &ProbeContext) -> PathBuf {
    let temp = ctx
        .var("WALLPIPER_TEMP_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| ctx.sys("/tmp/wallpiper"));
    temp.join("wallpiperd-ctl.sock")
}

fn check_daemon(ctx: &ProbeContext) -> WallpiperCheck {
    const ID: &str = "daemon";
    const LABEL: &str = "wallpiperd daemon";
    let socket = daemon_socket_path(ctx);
    if std::os::unix::net::UnixStream::connect(&socket).is_ok() {
        return check(
            ID,
            LABEL,
            CheckStatus::Ok,
            format!("running ({})", socket.display()),
            None,
        );
    }
    let mut detail = format!("not running (no listener on {})", socket.display());
    if ctx.flatpak {
        detail.push_str("; the host's /tmp is not visible inside Flatpak");
    }
    check(ID, LABEL, CheckStatus::Info, detail, None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};

    static COUNTER: AtomicUsize = AtomicUsize::new(0);

    struct Tree(PathBuf);

    impl Tree {
        fn new(tag: &str) -> Self {
            let n = COUNTER.fetch_add(1, AtomicOrdering::SeqCst);
            let dir = std::env::temp_dir()
                .join(format!("mural-wallpiper-{}-{tag}-{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        fn file(&self, rel: &str) -> PathBuf {
            let path = self.0.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, b"").unwrap();
            path
        }
        fn exe(&self, rel: &str) -> PathBuf {
            use std::os::unix::fs::PermissionsExt;
            let path = self.file(rel);
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            path
        }
        fn dir(&self, rel: &str) -> PathBuf {
            let path = self.0.join(rel);
            std::fs::create_dir_all(&path).unwrap();
            path
        }
        fn ctx(&self, env: &[(&str, &str)]) -> ProbeContext {
            ProbeContext {
                env: env
                    .iter()
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect(),
                home: Some(self.0.join("home")),
                root: self.0.join("root"),
                flatpak: false,
            }
        }
    }

    impl Drop for Tree {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn portal_name(env: &[(&str, &str)]) -> Option<String> {
        let tree = Tree::new("detect");
        detect_portal(&tree.ctx(env)).map(|p| p.name)
    }

    #[test]
    fn wallpiper_detects_desktop() {
        assert_eq!(
            portal_name(&[
                ("WALLPIPER_PORTAL", "sway"),
                ("HYPRLAND_INSTANCE_SIGNATURE", "x")
            ])
            .as_deref(),
            Some("sway")
        );
        assert_eq!(
            portal_name(&[("HYPRLAND_INSTANCE_SIGNATURE", "abc"), ("SWAYSOCK", "/s")]).as_deref(),
            Some("hyprland")
        );
        assert_eq!(
            portal_name(&[("SWAYSOCK", "/run/sway.sock")]).as_deref(),
            Some("sway")
        );
        assert_eq!(
            portal_name(&[("XDG_CURRENT_DESKTOP", "Hyprland")]).as_deref(),
            Some("hyprland")
        );
        assert_eq!(
            portal_name(&[("XDG_CURRENT_DESKTOP", "sway")]).as_deref(),
            Some("sway")
        );
        assert_eq!(
            portal_name(&[("XDG_CURRENT_DESKTOP", "COSMIC")]).as_deref(),
            Some("cosmic")
        );
        assert_eq!(
            portal_name(&[("XDG_CURRENT_DESKTOP", "ubuntu:GNOME")]).as_deref(),
            Some("gnome")
        );
        assert_eq!(
            portal_name(&[("XDG_CURRENT_DESKTOP", "KDE")]).as_deref(),
            Some("kde")
        );
        assert_eq!(
            portal_name(&[("XDG_CURRENT_DESKTOP", "i3"), ("DISPLAY", ":0")]).as_deref(),
            Some("i3")
        );
        assert_eq!(
            portal_name(&[("XDG_CURRENT_DESKTOP", "i3")]),
            None,
            "i3 needs X11"
        );
        assert_eq!(portal_name(&[("XDG_CURRENT_DESKTOP", "XFCE")]), None);
        assert_eq!(
            portal_name(&[("WALLPIPER_PORTAL", ""), ("XDG_CURRENT_DESKTOP", "KDE")]).as_deref(),
            Some("kde")
        );

        let tree = Tree::new("explicit");
        let p = detect_portal(&tree.ctx(&[("HYPRLAND_INSTANCE_SIGNATURE", "abc")])).unwrap();
        assert!(!p.explicit);
    }

    #[test]
    fn wallpiper_unsupported_desktop_fails_portal() {
        let tree = Tree::new("unsupported");
        let c = check_portal(&tree.ctx(&[("XDG_CURRENT_DESKTOP", "XFCE")]), None);
        assert_eq!(c.status, CheckStatus::Fail);
    }

    #[test]
    fn wallpiper_portal_binary_beside_daemon() {
        let tree = Tree::new("portal");
        let dir = tree.dir("wp");
        let ctx = tree.ctx(&[("HYPRLAND_INSTANCE_SIGNATURE", "abc")]);
        assert_eq!(check_portal(&ctx, Some(&dir)).status, CheckStatus::Fail);
        tree.exe("wp/wallpiper-portal-hyprland");
        assert_eq!(check_portal(&ctx, Some(&dir)).status, CheckStatus::Ok);
        let no_sig = tree.ctx(&[("XDG_CURRENT_DESKTOP", "Hyprland")]);
        assert_eq!(check_portal(&no_sig, Some(&dir)).status, CheckStatus::Warn);
    }

    #[test]
    fn wallpiper_kde_integration_detected() {
        let tree = Tree::new("kde");
        let ctx = tree.ctx(&[("XDG_CURRENT_DESKTOP", "KDE")]);
        assert_eq!(check_portal(&ctx, None).status, CheckStatus::Warn);
        tree.dir("home/.local/share/plasma/wallpapers/dev.wallpiper.kde");
        assert_eq!(check_portal(&ctx, None).status, CheckStatus::Ok);
    }

    #[test]
    fn wallpiper_binaries_prefer_override_dir() {
        let tree = Tree::new("bins");
        tree.exe("home/.local/lib/wallpiper/wallpiperd");
        tree.exe("home/.local/lib/wallpiper/wallpiperctl");
        tree.exe("build/wallpiperd");
        tree.exe("build/wallpiperctl");
        tree.file("build/not-exec/wallpiperd");

        let ctx = tree.ctx(&[]);
        let (c, dir) = check_binaries(&ctx);
        assert_eq!(c.status, CheckStatus::Ok);
        assert!(dir.unwrap().ends_with("home/.local/lib/wallpiper"));

        let build = tree.0.join("build").display().to_string();
        let ctx = tree.ctx(&[(WALLPIPER_DIR_ENV, &build)]);
        let (c, dir) = check_binaries(&ctx);
        assert_eq!(c.status, CheckStatus::Ok);
        assert!(dir.unwrap().ends_with("build"));
        assert!(c.detail.contains(WALLPIPER_DIR_ENV));

        let empty = Tree::new("nobins");
        let (c, dir) = check_binaries(&empty.ctx(&[("PATH", "/nonexistent")]));
        assert_eq!(c.status, CheckStatus::Fail);
        assert!(dir.is_none());
        assert!(c.hint.is_some());
    }

    #[test]
    fn wallpiper_parses_library_folders() {
        let vdf = r#"
"libraryfolders"
{
	"0"
	{
		"path"		"/home/u/.local/share/Steam"
		"label"		""
		"apps"
		{
			"431960"		"123"
		}
	}
	"1"
	{
		"path"		"/mnt/games/Steam \"Lib\""
	}
	"2"
	{
		"path"		"D:\\SteamLibrary"
	}
}
"#;
        assert_eq!(
            parse_library_folders(vdf),
            vec![
                PathBuf::from("/home/u/.local/share/Steam"),
                PathBuf::from("/mnt/games/Steam \"Lib\""),
                PathBuf::from("D:\\SteamLibrary"),
            ]
        );
        assert!(parse_library_folders("").is_empty());
    }

    #[test]
    fn wallpiper_finds_we_in_secondary_library() {
        let tree = Tree::new("we");
        let root = tree.dir("home/.local/share/Steam");
        let lib = tree.dir("games");
        std::fs::create_dir_all(root.join("steamapps")).unwrap();
        std::fs::write(
            root.join("steamapps/libraryfolders.vdf"),
            format!(
                "\"0\" {{ \"path\" \"{}\" }}\n\"path\"  \"{}\"\n",
                root.display(),
                lib.display()
            ),
        )
        .unwrap();
        let ctx = tree.ctx(&[]);
        assert_eq!(
            check_wallpaper_engine(&ctx, &root).status,
            CheckStatus::Fail
        );
        tree.file("games/steamapps/common/wallpaper_engine/wallpaper64.exe");
        let c = check_wallpaper_engine(&ctx, &root);
        assert_eq!(c.status, CheckStatus::Warn);
        assert!(c.hint.unwrap().contains("WALLPIPER_WE_EXE"));
        tree.file("home/.local/share/Steam/steamapps/common/wallpaper_engine/wallpaper64.exe");
        assert_eq!(check_wallpaper_engine(&ctx, &root).status, CheckStatus::Ok);
    }

    #[test]
    fn wallpiper_natural_compare_matches_c() {
        assert_eq!(
            natural_compare("GE-Proton10-9", "GE-Proton10-10"),
            Ordering::Less
        );
        assert_eq!(natural_compare("Proton 9.0", "Proton 10.0"), Ordering::Less);
        assert_eq!(natural_compare("a007", "a7"), Ordering::Equal);
        assert_eq!(natural_compare("abc", "abcd"), Ordering::Less);
        assert_eq!(natural_compare("b", "a"), Ordering::Greater);
    }

    #[test]
    fn wallpiper_enumerates_and_picks_proton() {
        let tree = Tree::new("proton");
        let root = tree.dir("steam");
        tree.file("steam/compatibilitytools.d/GE-Proton10-9/proton");
        tree.file("steam/compatibilitytools.d/GE-Proton10-10/proton");
        tree.file("steam/compatibilitytools.d/GE-Proton10-10/files/bin/wine");
        tree.dir("steam/compatibilitytools.d/NoProton");
        tree.file("steam/compatibilitytools.d/.hidden/proton");

        let found = proton_candidates(&root);
        assert_eq!(found.len(), 2);
        assert!(found[0].ends_with("GE-Proton10-10/proton"));
        let c = check_proton(&tree.ctx(&[]), &root);
        assert_eq!(c.status, CheckStatus::Ok);
        assert!(c.detail.contains("would use"));

        // steamapps/common sorts after compatibilitytools.d, so with a
        // descending sort wallpiper prefers it, just like the C code.
        tree.file("steam/steamapps/common/Proton 9.0 (Beta)/proton");
        let found = proton_candidates(&root);
        assert_eq!(found.len(), 3);
        assert!(found[0].ends_with("Proton 9.0 (Beta)/proton"));
        assert_eq!(
            check_proton(&tree.ctx(&[]), &root).status,
            CheckStatus::Warn,
            "no wine"
        );

        let override_bin = tree.file("custom/proton").display().to_string();
        let c = check_proton(&tree.ctx(&[("WALLPIPER_PROTON_BIN", &override_bin)]), &root);
        assert!(c.detail.contains("WALLPIPER_PROTON_BIN"));
        let c = check_proton(
            &tree.ctx(&[("WALLPIPER_PROTON_BIN", "/nonexistent/proton")]),
            &root,
        );
        assert_eq!(c.status, CheckStatus::Fail);

        let empty = Tree::new("noproton");
        let root = empty.dir("steam");
        assert_eq!(
            check_proton(&empty.ctx(&[]), &root).status,
            CheckStatus::Fail
        );
    }

    #[test]
    fn wallpiper_ready_requires_no_fail() {
        let mk = |s| check("x", "x", s, "", None);
        assert!(
            WallpiperStatus::from_checks(vec![
                mk(CheckStatus::Ok),
                mk(CheckStatus::Warn),
                mk(CheckStatus::Info)
            ])
            .ready
        );
        assert!(
            !WallpiperStatus::from_checks(vec![mk(CheckStatus::Ok), mk(CheckStatus::Fail)]).ready
        );
        assert!(WallpiperStatus::from_checks(vec![]).ready);
    }

    #[test]
    fn wallpiper_full_fake_tree_is_ready() {
        let tree = Tree::new("full");
        tree.exe("home/.local/lib/wallpiper/wallpiperd");
        tree.exe("home/.local/lib/wallpiper/wallpiperctl");
        tree.exe("home/.local/lib/wallpiper/wallpiper-portal-sway");
        tree.file("home/.local/share/Steam/steamapps/common/wallpaper_engine/wallpaper64.exe");
        tree.file("home/.local/share/Steam/compatibilitytools.d/GE-Proton11-5/proton");
        tree.file("home/.local/share/Steam/compatibilitytools.d/GE-Proton11-5/files/bin/wine");
        tree.file("root/dev/dri/renderD128");
        let temp = tree.dir("wptmp").display().to_string();
        let status = check_with(&tree.ctx(&[("SWAYSOCK", "/x"), ("WALLPIPER_TEMP_DIR", &temp)]));
        let ids: Vec<&str> = status.checks.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "binaries",
                "portal",
                "steam_root",
                "wallpaper_engine",
                "we_install",
                "proton",
                "prefix",
                "render_node",
                "daemon"
            ]
        );
        assert!(status.ready, "{status:#?}");
        let json = serde_json::to_value(&status).unwrap();
        assert_eq!(json["checks"][4]["status"], "ok");
        assert_eq!(json["checks"][6]["status"], "info");
        assert_eq!(json["checks"][8]["status"], "info");
    }

    #[test]
    fn wallpiper_flags_stale_install_and_dialogs() {
        let tree = Tree::new("stale");
        let we = "home/.local/share/Steam/steamapps/common/wallpaper_engine";
        tree.file(&format!("{we}/wallpaper64.exe"));
        // Installed (old) 32-bit libcef, then a newer distribution copy.
        let mut pe32 = vec![0u8; 0x80];
        pe32[0x3c] = 0x40;
        pe32[0x40..0x44].copy_from_slice(b"PE\0\0");
        pe32[0x44..0x46].copy_from_slice(&0x14cu16.to_le_bytes());
        std::fs::write(tree.file(&format!("{we}/bin/libcef.dll")), &pe32).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(1100));
        tree.file(&format!("{we}/distribution/bin/libcef.dll"));
        tree.file(&format!("{we}/distribution/bin/only-in-distribution.dll"));
        std::fs::write(
            tree.file(&format!("{we}/config.json")),
            r#"{"steamuser":{"general":{"user":{"hasshownwelcomedialog":false,"safemode":true}}}}"#,
        )
        .unwrap();
        let root = tree.0.join("home/.local/share/Steam");
        let c = check_we_install(&tree.ctx(&[]), &root);
        assert_eq!(c.status, CheckStatus::Warn, "{c:#?}");
        assert!(c.detail.contains("32-bit"), "{}", c.detail);
        assert!(c.detail.contains("1 file(s) older"), "{}", c.detail);
        assert!(c.detail.contains("welcome dialog") && c.detail.contains("safe mode"));
        assert!(c.hint.as_deref().unwrap().contains("distribution/"));
    }

    /// Run with `cargo test wallpiper_real_host -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn wallpiper_real_host() {
        println!(
            "{}",
            serde_json::to_string_pretty(&check_prerequisites()).unwrap()
        );
    }
}
