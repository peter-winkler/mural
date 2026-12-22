//! Wallpaper Engine → Mural conversion module.
//!
//! Provides a single public entry point, `convert_wallpaper`, plus a rich set
//! of sub-modules that handle each step of the conversion pipeline.

pub mod animation;
pub mod auto;
pub mod assets;
pub mod blend;
pub mod effects;
pub mod fidelity;
pub mod helpers;
pub mod particles;
pub mod properties;
pub mod puppet;
pub mod scene;
pub mod shader;
pub mod transform;
pub mod typefix;
pub mod types;
pub mod vertex;
pub mod video;
pub mod web;

pub use types::ConversionResult;

use crate::wallpaper::manifest::{ManifestSource, MuralManifest};
use anyhow::{bail, Context, Result};
use std::path::Path;

/// Convert a Wallpaper Engine workshop directory to a Mural native wallpaper.
///
/// Reads `project.json` from `we_dir` and dispatches to the appropriate
/// type-specific conversion path.  The new wallpaper is created under
/// the Mural creator directory (`~/.local/share/mural/created/`).
/// Whether a conversion warning is a converter diagnostic (what it did)
/// rather than something the converted wallpaper loses. Diagnostics go to the
/// log; only the losses are worth showing a user after a conversion.
pub fn is_conversion_note(warning: &str) -> bool {
    const NOTES: &[&str] = &[
        "vertex shader inlined for varyings",
        "Remaining g_* uniforms",
        "Unknown WE varyings found",
        "review recommended",
        "— JS particle system",
        ": directional velocity ",
        ": sprite sheet ",
        "using default state",
        "resolved as a layer-local image composite input",
        "group with nothing to draw",
    ];
    NOTES.iter().any(|n| warning.contains(n))
}

pub fn convert_wallpaper(we_dir: &Path) -> Result<ConversionResult> {
    let base = helpers::conversion_base_dir()?;
    // A failed or panicking conversion must not leave its half-made output
    // behind: each one used to leave an empty directory, and the next attempt
    // then got a "-1" name.
    let guard = NewDirGuard::new(&base);
    let mut result = convert_inner(we_dir)?;
    guard.disarm();

    let mut out = std::path::PathBuf::from(&result.path);
    let source = ManifestSource {
        kind: "steam_workshop".into(),
        workshop_id: workshop_id_of(we_dir),
        original_path: we_dir.to_string_lossy().into_owned(),
        converted_at: chrono::Utc::now().to_rfc3339(),
        converter: env!("CARGO_PKG_VERSION").into(),
        fidelity: Some(fidelity::assess(&result.warnings)),
    };
    let mut manifest = MuralManifest::load(&out)?;
    manifest.source = Some(source.clone());
    helpers::write_manifest(&out, &manifest)?;
    if let Some(id) = &source.workshop_id {
        remove_superseded_conversions(&base, &out, id);
        if let Some(renamed) = reclaim_base_name(&out) {
            out = renamed;
            result.path = out.to_string_lossy().into_owned();
        }
    }
    Ok(result)
}

/// The Workshop item id of a Wallpaper Engine directory: its name when that
/// is the numeric id (Steam's layout), else project.json's `workshopid`.
pub fn workshop_id_of(we_dir: &Path) -> Option<String> {
    let name = we_dir.file_name()?.to_string_lossy();
    if !name.is_empty() && name.chars().all(|c| c.is_ascii_digit()) {
        return Some(name.into_owned());
    }
    let raw = std::fs::read_to_string(we_dir.join("project.json")).ok()?;
    let json: serde_json::Value = serde_json::from_str(raw.trim_start_matches('\u{feff}')).ok()?;
    match &json["workshopid"] {
        serde_json::Value::String(s) if !s.is_empty() => Some(s.clone()),
        serde_json::Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// Every converted wallpaper under `base`, by the Workshop id it came from.
pub fn conversions_by_workshop_id(base: &Path) -> std::collections::HashMap<String, std::path::PathBuf> {
    let mut found = std::collections::HashMap::new();
    let Ok(entries) = std::fs::read_dir(base) else { return found };
    for entry in entries.flatten() {
        let dir = entry.path();
        let Ok(manifest) = MuralManifest::load(&dir) else { continue };
        if let Some(id) = manifest.source.and_then(|s| s.workshop_id) {
            found.insert(id, dir);
        }
    }
    found
}

/// A new conversion of the same Workshop item replaces the older ones.
fn remove_superseded_conversions(base: &Path, keep: &Path, workshop_id: &str) {
    let Ok(entries) = std::fs::read_dir(base) else { return };
    for entry in entries.flatten() {
        let dir = entry.path();
        if dir == keep {
            continue;
        }
        let same = MuralManifest::load(&dir)
            .ok()
            .and_then(|m| m.source)
            .and_then(|s| s.workshop_id)
            .is_some_and(|id| id == workshop_id);
        if same {
            log::info!("[convert] replacing older conversion {}", dir.display());
            if let Err(e) = std::fs::remove_dir_all(&dir) {
                log::warn!("[convert] could not remove {}: {e}", dir.display());
            }
        }
    }
}

/// `cybering-1` becomes `cybering` once the conversion it replaced is gone.
fn reclaim_base_name(dir: &Path) -> Option<std::path::PathBuf> {
    let name = dir.file_name()?.to_str()?;
    let (stem, n) = name.rsplit_once('-')?;
    if stem.is_empty() || n.is_empty() || !n.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let target = dir.with_file_name(stem);
    if target.exists() {
        return None;
    }
    std::fs::rename(dir, &target).ok()?;
    Some(target)
}

/// Removes directories created under `base` after it was made, unless
/// disarmed: the cleanup for a conversion that failed or panicked.
struct NewDirGuard {
    base: std::path::PathBuf,
    before: std::collections::HashSet<std::path::PathBuf>,
    armed: bool,
}

impl NewDirGuard {
    fn new(base: &Path) -> Self {
        Self { base: base.to_path_buf(), before: list_dirs(base), armed: true }
    }
    fn disarm(mut self) {
        self.armed = false;
    }
}

impl Drop for NewDirGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        for dir in list_dirs(&self.base).difference(&self.before) {
            log::info!("[convert] removing output of failed conversion {}", dir.display());
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

fn list_dirs(base: &Path) -> std::collections::HashSet<std::path::PathBuf> {
    std::fs::read_dir(base)
        .map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect())
        .unwrap_or_default()
}

fn convert_inner(we_dir: &Path) -> Result<ConversionResult> {
    let project_path = we_dir.join("project.json");
    if !project_path.exists() {
        bail!("No project.json found in '{}'", we_dir.display());
    }

    let raw = std::fs::read_to_string(&project_path).with_context(|| {
        format!(
            "Failed to read project.json at '{}'",
            project_path.display()
        )
    })?;
    let json: serde_json::Value = serde_json::from_str(raw.trim_start_matches('\u{feff}'))
        .with_context(|| {
            format!(
                "Failed to parse project.json at '{}'",
                project_path.display()
            )
        })?;
    let (json, we_dir) = resolve_preset(json, we_dir)?;
    let project: types::WeProject = serde_json::from_value(json).with_context(|| {
        format!(
            "Failed to parse project.json at '{}'",
            project_path.display()
        )
    })?;
    let we_dir = we_dir.as_path();

    match project.wallpaper_type.to_lowercase().as_str() {
        "video" => video::convert_video(we_dir, &project),
        "web" => web::convert_web(we_dir, &project),
        "scene" => scene::convert_scene(we_dir, &project),
        other => bail!(
            "Unsupported Wallpaper Engine type '{}' — only video/web/scene are convertible",
            other
        ),
    }
}

/// A Workshop *preset* has no `type` of its own: it names the wallpaper it
/// configures (`dependency`, a sibling Workshop item) and a set of property
/// values (`preset`). Returns the base wallpaper's project with those values
/// applied and the preset's title, plus the directory holding its files.
/// Anything else is returned unchanged.
fn resolve_preset(
    json: serde_json::Value,
    we_dir: &Path,
) -> Result<(serde_json::Value, std::path::PathBuf)> {
    let has_type = json.get("type").is_some_and(|t| !t.is_null());
    let dependency = json
        .get("dependency")
        .and_then(|d| d.as_str())
        .map(str::to_string);
    let Some(dep) = dependency.filter(|_| !has_type) else {
        return Ok((json, we_dir.to_path_buf()));
    };
    let dep_dir = we_dir
        .parent()
        .map(|p| p.join(&dep))
        .filter(|d| d.join("project.json").is_file())
        .with_context(|| {
            format!("This is a preset of Workshop item {dep}, which is not downloaded — subscribe to it first")
        })?;
    let base_raw = std::fs::read_to_string(dep_dir.join("project.json"))?;
    let mut base: serde_json::Value = serde_json::from_str(base_raw.trim_start_matches('\u{feff}'))
        .with_context(|| format!("Failed to parse project.json of Workshop item {dep}"))?;
    if let (Some(preset), Some(props)) = (
        json.get("preset").and_then(|p| p.as_object()),
        base.pointer_mut("/general/properties")
            .and_then(|p| p.as_object_mut()),
    ) {
        for (key, value) in preset {
            if let Some(prop) = props.get_mut(key).and_then(|p| p.as_object_mut()) {
                if !value.is_null() {
                    prop.insert("value".into(), value.clone());
                }
            }
        }
    }
    for key in ["title", "description", "preview"] {
        if let Some(v) = json.get(key).filter(|v| !v.is_null()) {
            base[key] = v.clone();
        }
    }
    Ok((base, dep_dir))
}

#[cfg(test)]
mod source_link_tests {
    use super::*;

    fn tmp(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("mural-link-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn converted(base: &Path, dir: &str, workshop_id: Option<&str>) -> std::path::PathBuf {
        let d = base.join(dir);
        std::fs::create_dir_all(&d).unwrap();
        let source = workshop_id.map(|id| {
            serde_json::json!({ "kind": "steam_workshop", "workshop_id": id,
                "original_path": "/w", "converted_at": "t", "converter": "0" })
        });
        let mut m = serde_json::json!({ "version": "1", "type": "web", "title": dir, "entry": "index.html" });
        if let Some(s) = source {
            m["source"] = s;
        }
        std::fs::write(d.join("mural.json"), m.to_string()).unwrap();
        d
    }

    #[test]
    fn failed_conversion_leaves_no_directory() {
        let base = tmp("guard");
        let kept = base.join("made-before");
        std::fs::create_dir_all(&kept).unwrap();
        {
            let _guard = NewDirGuard::new(&base);
            std::fs::create_dir_all(base.join("half-made")).unwrap();
        } // dropped armed: the conversion failed
        assert!(kept.exists());
        assert!(!base.join("half-made").exists());

        let guard = NewDirGuard::new(&base);
        std::fs::create_dir_all(base.join("finished")).unwrap();
        guard.disarm();
        assert!(base.join("finished").exists());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn conversions_are_found_by_workshop_id_and_superseded() {
        let base = tmp("index");
        let old = converted(&base, "cybering", Some("2326102392"));
        let new = converted(&base, "cybering-1", Some("2326102392"));
        let mine = converted(&base, "toon-ocean", None);
        remove_superseded_conversions(&base, &new, "2326102392");
        assert!(!old.exists() && new.exists() && mine.exists());
        let renamed = reclaim_base_name(&new).expect("cybering is free again");
        assert_eq!(renamed, old);
        assert_eq!(reclaim_base_name(&mine), None, "no numeric suffix");
        let found = conversions_by_workshop_id(&base);
        assert_eq!(found.len(), 1);
        assert_eq!(found["2326102392"], renamed);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn workshop_id_comes_from_the_directory_or_project_json() {
        let base = tmp("wid");
        let steam = base.join("2326102392");
        std::fs::create_dir_all(&steam).unwrap();
        assert_eq!(workshop_id_of(&steam).as_deref(), Some("2326102392"));
        let local = base.join("my-copy");
        std::fs::create_dir_all(&local).unwrap();
        std::fs::write(local.join("project.json"), r#"{"workshopid": 860771710}"#).unwrap();
        assert_eq!(workshop_id_of(&local).as_deref(), Some("860771710"));
        std::fs::write(local.join("project.json"), r#"{"title": "x"}"#).unwrap();
        assert_eq!(workshop_id_of(&local), None);
        let _ = std::fs::remove_dir_all(&base);
    }
}

#[cfg(test)]
mod preset_tests {
    use super::*;

    #[test]
    fn preset_applies_values_to_dependency() {
        let root = std::env::temp_dir().join(format!("mural-preset-{}", std::process::id()));
        let (base, preset) = (root.join("100"), root.join("200"));
        std::fs::create_dir_all(&base).unwrap();
        std::fs::create_dir_all(&preset).unwrap();
        std::fs::write(
            base.join("project.json"),
            r#"{"type":"web","file":"index.html","title":"Base","general":{"properties":{"speed":{"type":"slider","value":1}}}}"#,
        )
        .unwrap();
        let json: serde_json::Value = serde_json::from_str(
            r#"{"title":"Fast preset","dependency":"100","preset":{"speed":5,"unknown":1}}"#,
        )
        .unwrap();
        let (out, dir) = resolve_preset(json, &preset).unwrap();
        assert_eq!(dir, base);
        assert_eq!(out["type"], "web");
        assert_eq!(out["title"], "Fast preset");
        assert_eq!(out["general"]["properties"]["speed"]["value"], 5);
        let missing: serde_json::Value = serde_json::from_str(r#"{"dependency":"999"}"#).unwrap();
        assert!(resolve_preset(missing, &preset)
            .unwrap_err()
            .to_string()
            .contains("999"));
        let _ = std::fs::remove_dir_all(root);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Batch-analyse every WE workshop wallpaper in the Steam library.
    ///
    /// For each scene wallpaper: opens scene.pkg, converts every GLSL shader
    /// via `convert_we_glsl`, and collects conversion warnings/issues.
    /// No files are written to disk — pure analysis only.
    ///
    /// Run with:  cargo test batch_analyse_workshop -- --ignored --nocapture 2>&1 | less
    #[test]
    #[ignore]
    fn batch_analyse_workshop() {
        use super::shader::convert_we_glsl;
        use crate::wallpaper::pkg::PkgArchive;
        use std::collections::BTreeMap;

        let workshop_dir =
            std::path::Path::new("/home/peter/.steam/steam/steamapps/workshop/content/431960");
        if !workshop_dir.exists() {
            println!("Workshop dir not found, skipping.");
            return;
        }

        // issue_counts: issue-prefix → (count, example wallpaper id)
        let mut issue_counts: BTreeMap<String, (usize, String)> = BTreeMap::new();
        let mut n_scene = 0usize;
        let mut n_video = 0usize;
        let mut n_web = 0usize;
        let mut n_other = 0usize;
        let mut n_err = 0usize;
        let mut n_shaders = 0usize;

        let mut entries: Vec<_> = std::fs::read_dir(workshop_dir)
            .expect("read workshop dir")
            .flatten()
            .collect();
        entries.sort_by_key(|e| e.file_name());

        for entry in &entries {
            let we_dir = entry.path();
            let proj_path = we_dir.join("project.json");
            if !proj_path.exists() {
                continue;
            }

            let raw = match std::fs::read_to_string(&proj_path) {
                Ok(s) => s,
                Err(_) => {
                    n_err += 1;
                    continue;
                }
            };
            let proj: serde_json::Value = match serde_json::from_str(&raw) {
                Ok(v) => v,
                Err(_) => {
                    n_err += 1;
                    continue;
                }
            };
            let wtype = proj
                .get("type")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown");
            let wid = entry.file_name().to_string_lossy().to_string();

            match wtype {
                "video" => {
                    n_video += 1;
                    continue;
                }
                "web" => {
                    n_web += 1;
                    continue;
                }
                "scene" => n_scene += 1,
                _ => {
                    n_other += 1;
                    continue;
                }
            }

            // Find scene.pkg
            let pkg_path = we_dir.join("scene.pkg");
            if !pkg_path.exists() {
                continue;
            }
            let mut pkg = match PkgArchive::open(&pkg_path) {
                Ok(p) => p,
                Err(e) => {
                    let key = format!(
                        "pkg-open-error: {}",
                        e.to_string().lines().next().unwrap_or("?")
                    );
                    issue_counts
                        .entry(key)
                        .and_modify(|(c, _)| *c += 1)
                        .or_insert((1, wid.clone()));
                    continue;
                }
            };

            // Collect GLSL shader filenames from the pkg
            let glsl_names: Vec<String> = pkg
                .entries()
                .iter()
                .filter(|e| {
                    let n = e.name.to_lowercase();
                    n.ends_with(".glsl") || n.ends_with(".frag") || n.ends_with(".vert")
                })
                .map(|e| e.name.clone())
                .collect();

            for name in glsl_names {
                let bytes = match pkg.read_file(&name) {
                    Ok(Some(b)) => b,
                    _ => continue,
                };
                let src = match std::str::from_utf8(&bytes) {
                    Ok(s) => s.to_string(),
                    Err(_) => continue,
                };
                n_shaders += 1;

                let (_out, _props, issues) = convert_we_glsl(&src);
                for issue in issues {
                    // Normalise to a short prefix so similar issues group together
                    let key = issue
                        .char_indices()
                        .nth(80)
                        .map(|(i, _)| issue[..i].to_string())
                        .unwrap_or_else(|| issue.clone());
                    issue_counts
                        .entry(key)
                        .and_modify(|(c, _)| *c += 1)
                        .or_insert((1, wid.clone()));
                }
            }
        }

        // ── Report ───────────────────────────────────────────────────────────
        println!("\n=== Batch Workshop Analysis ===");
        println!("Total wallpapers : {}", entries.len());
        println!("  scene          : {n_scene}");
        println!("  video          : {n_video}");
        println!("  web            : {n_web}");
        println!("  other/unknown  : {n_other}");
        println!("  read errors    : {n_err}");
        println!("Shaders analysed : {n_shaders}");
        println!();

        if issue_counts.is_empty() {
            println!("No conversion issues found!");
        } else {
            // Sort by count descending
            let mut sorted: Vec<_> = issue_counts.iter().collect();
            sorted.sort_by(|a, b| b.1 .0.cmp(&a.1 .0));
            println!("{:<6}  {:<12}  {}", "COUNT", "EXAMPLE ID", "ISSUE");
            println!("{}", "-".repeat(100));
            for (issue, (count, example)) in &sorted {
                println!("{:<6}  {:<12}  {}", count, example, issue);
            }
        }
    }

    /// Re-convert 群樱守望4k (3006959414) to the created dir.
    ///
    /// Run with: cargo test reconvert_sakura -- --ignored --nocapture
    #[test]
    #[ignore]
    fn reconvert_sakura() {
        let workshop_path = std::path::PathBuf::from(
            "/home/peter/.local/share/Steam/steamapps/workshop/content/431960/3006959414",
        );
        match convert_wallpaper(&workshop_path) {
            Ok(r) => {
                println!("OK: {}", r.path);
                for w in &r.warnings {
                    println!("  warn: {}", w);
                }
            }
            Err(e) => println!("ERR: {}", e),
        }
    }

    /// Re-convert a specific workshop wallpaper to the created dir.
    ///
    /// Run with: cargo test reconvert_wallpaper -- --ignored --nocapture
    #[test]
    #[ignore]
    fn reconvert_wallpaper() {
        let workshop_path = std::path::PathBuf::from(
            "/home/peter/.local/share/Steam/steamapps/workshop/content/431960/3139665355",
        );
        match convert_wallpaper(&workshop_path) {
            Ok(r) => {
                println!("OK: {}", r.path);
                for w in &r.warnings {
                    println!("  warn: {}", w);
                }
            }
            Err(e) => println!("ERR: {}", e),
        }
    }

    /// Full conversion of every scene wallpaper in the Steam workshop directory.
    ///
    /// For each scene: calls `convert_wallpaper()`, writes to a temp dir under
    /// `/tmp/mural-batch-test/`, then parses every generated `.glsl` with the
    /// `glsl` crate to measure shader compilation success rate.
    ///
    /// Reports:
    ///   - Convert pass/fail counts (and per-wallpaper error messages for fails)
    ///   - Warning histogram (most common warnings across all wallpapers)
    ///   - Shader parse success rate (GLSL AST parse via `glsl` crate)
    ///   - Feature coverage: effects, particles, blend modes, vertex shaders
    ///   - Summary: "X/N converted, Y/Z shaders compiled"
    ///
    /// Target: >80% converted without errors, >95% of shaders parse cleanly.
    ///
    /// Run with: cargo test batch_convert_all_workshop -- --ignored --nocapture 2>&1 | less
    #[test]
    #[ignore]
    fn batch_convert_all_workshop() {
        use glsl::parser::Parse as _;
        use glsl::syntax::TranslationUnit;
        use std::collections::BTreeMap;
        use std::io::Write as _;

        // ── Find workshop dir ─────────────────────────────────────────────────
        let workshop_dirs = [
            "/home/peter/.steam/steam/steamapps/workshop/content/431960",
            "/home/peter/.local/share/Steam/steamapps/workshop/content/431960",
        ];
        let workshop_dir = workshop_dirs
            .iter()
            .map(std::path::Path::new)
            .find(|p| p.exists());
        let workshop_dir = match workshop_dir {
            Some(d) => d,
            None => {
                println!("No workshop dir found, skipping.");
                return;
            }
        };

        let out_base = std::path::Path::new("/tmp/mural-batch-test");
        std::fs::create_dir_all(out_base).expect("create /tmp/mural-batch-test");

        // ── Per-wallpaper counters ─────────────────────────────────────────────
        let mut n_total = 0usize;
        let mut n_scene = 0usize;
        let mut n_video = 0usize;
        let mut n_web = 0usize;
        let mut n_other = 0usize;
        let mut n_ok = 0usize;
        let mut n_fail = 0usize;
        let mut n_warn_only = 0usize;

        // ── Shader parse counters ──────────────────────────────────────────────
        let mut shaders_total = 0usize;
        let mut shaders_ok = 0usize;
        let mut shaders_fail = 0usize;
        let mut shaders_vertex = 0usize;

        // ── Feature coverage ──────────────────────────────────────────────────
        let mut n_with_particles = 0usize;
        let mut n_with_effects = 0usize;
        let mut n_with_vert = 0usize;
        let mut n_multipass = 0usize; // wallpapers with ≥2 shader layers per effect

        // ── Warning histogram ─────────────────────────────────────────────────
        let mut warn_counts: BTreeMap<String, usize> = BTreeMap::new();

        // ── Per-wallpaper failure log ─────────────────────────────────────────
        let mut fail_log: Vec<(String, String)> = Vec::new();

        let mut entries: Vec<_> = std::fs::read_dir(workshop_dir)
            .expect("read workshop dir")
            .flatten()
            .collect();
        entries.sort_by_key(|e| e.file_name());
        n_total = entries.len();

        let stdout = std::io::stdout();
        let mut lock = stdout.lock();

        for entry in &entries {
            let we_dir = entry.path();
            let wid = entry.file_name().to_string_lossy().to_string();
            let proj_path = we_dir.join("project.json");
            if !proj_path.exists() {
                continue;
            }

            let raw = match std::fs::read_to_string(&proj_path) {
                Ok(s) => s,
                Err(_) => {
                    n_fail += 1;
                    continue;
                }
            };
            let wtype = serde_json::from_str::<serde_json::Value>(&raw)
                .ok()
                .and_then(|v| {
                    v.get("type")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_lowercase())
                })
                .unwrap_or_default();

            match wtype.as_str() {
                "video" => {
                    n_video += 1;
                    continue;
                }
                "web" => {
                    n_web += 1;
                    continue;
                }
                "scene" => n_scene += 1,
                _ => {
                    n_other += 1;
                    continue;
                }
            }

            // Create per-wallpaper output dir
            let dest = out_base.join(&wid);
            std::fs::create_dir_all(&dest).ok();

            // Override the mural created dir for this test by temporarily setting
            // XDG_DATA_HOME so create_conversion_dir writes into our test dir.
            // Instead, call convert_wallpaper and rename the output.
            let result = convert_wallpaper(&we_dir);

            match result {
                Err(e) => {
                    n_fail += 1;
                    fail_log.push((
                        wid.clone(),
                        e.to_string().lines().next().unwrap_or("?").to_string(),
                    ));
                    continue;
                }
                Ok(r) => {
                    // Count warnings
                    if r.warnings.is_empty() {
                        n_ok += 1;
                    } else {
                        n_warn_only += 1;
                        for w in &r.warnings {
                            let key = w
                                .char_indices()
                                .nth(70)
                                .map(|(i, _)| w[..i].to_string())
                                .unwrap_or_else(|| w.clone());
                            *warn_counts.entry(key).or_insert(0) += 1;
                        }
                    }

                    // Analyse the converted wallpaper
                    let out_dir = std::path::Path::new(&r.path);

                    // Parse mural.json to get layer info
                    let manifest_path = out_dir.join("mural.json");
                    let manifest_str = std::fs::read_to_string(&manifest_path).unwrap_or_default();
                    let manifest: serde_json::Value =
                        serde_json::from_str(&manifest_str).unwrap_or_default();
                    let layers = manifest.get("layers").and_then(|v| v.as_array());

                    let mut local_shader_layers = 0usize;
                    let mut local_particle_layers = 0usize;
                    let mut local_vert_layers = 0usize;

                    if let Some(layers) = layers {
                        for layer in layers {
                            let lt = layer.get("type").and_then(|v| v.as_str()).unwrap_or("");
                            if lt == "shader" || lt == "particle" {
                                local_shader_layers += 1;
                            }
                            if lt == "particle" {
                                local_particle_layers += 1;
                            }
                            if layer.get("vertex_src").is_some() {
                                local_vert_layers += 1;
                            }
                        }
                    }

                    if local_particle_layers > 0 {
                        n_with_particles += 1;
                    }
                    if local_shader_layers > 1 {
                        n_with_effects += 1;
                    }
                    if local_vert_layers > 0 {
                        n_with_vert += 1;
                    }
                    // If >2× shader layers the wallpaper likely has multi-pass effects
                    if local_shader_layers >= 4 {
                        n_multipass += 1;
                    }

                    // Parse every generated .glsl with the glsl crate
                    let glsl_files: Vec<_> = std::fs::read_dir(out_dir)
                        .into_iter()
                        .flatten()
                        .flatten()
                        .filter(|e| e.path().extension().and_then(|x| x.to_str()) == Some("glsl"))
                        .collect();

                    for gf in &glsl_files {
                        let src = match std::fs::read_to_string(gf.path()) {
                            Ok(s) => s,
                            Err(_) => continue,
                        };
                        let fname = gf.file_name().to_string_lossy().into_owned();
                        let is_vert = fname.ends_with(".vert.glsl");

                        if is_vert {
                            shaders_vertex += 1;
                        } else {
                            shaders_total += 1;
                        }

                        // Wrap in a fake main() if it uses mainImage() convention
                        let parse_src = if src.contains("void mainImage") {
                            format!(
                                "{src}\nvoid main() {{ mainImage(gl_FragColor, gl_FragCoord.xy); }}"
                            )
                        } else {
                            src.clone()
                        };

                        match TranslationUnit::parse(&parse_src) {
                            Ok(_) => {
                                if !is_vert {
                                    shaders_ok += 1;
                                }
                            }
                            Err(_) => {
                                if !is_vert {
                                    shaders_fail += 1;
                                }
                            }
                        }
                    }

                    // Clean up the converted dir to save disk space
                    std::fs::remove_dir_all(out_dir).ok();
                }
            }

            let _ = write!(
                lock,
                "\r  [{}/{}] scenes processed...",
                n_ok + n_warn_only + n_fail,
                n_scene
            );
            let _ = lock.flush();
        }

        // ── Report ─────────────────────────────────────────────────────────────
        println!();
        println!();
        println!("╔══════════════════════════════════════════════════════╗");
        println!("║          Mural WE Batch Conversion Report            ║");
        println!("╚══════════════════════════════════════════════════════╝");
        println!();
        println!("Workshop wallpapers : {n_total}");
        println!("  scene             : {n_scene}");
        println!("  video             : {n_video}");
        println!("  web               : {n_web}");
        println!("  other/unknown     : {n_other}");
        println!();
        println!("── Conversion results ──────────────────────────────────");
        let pct = |a: usize, b: usize| {
            if b == 0 {
                0.0
            } else {
                a as f64 / b as f64 * 100.0
            }
        };
        println!(
            "  OK (no warnings)  : {:4}  ({:.1}%)",
            n_ok,
            pct(n_ok, n_scene)
        );
        println!(
            "  OK with warnings  : {:4}  ({:.1}%)",
            n_warn_only,
            pct(n_warn_only, n_scene)
        );
        println!(
            "  Errors            : {:4}  ({:.1}%)",
            n_fail,
            pct(n_fail, n_scene)
        );
        let n_converted = n_ok + n_warn_only;
        println!(
            "  → Converted       : {n_converted}/{n_scene}  ({:.1}%)",
            pct(n_converted, n_scene)
        );
        println!();
        println!("── Shader parse (fragment only) ────────────────────────");
        println!("  Total parsed      : {shaders_total}");
        println!(
            "  Parse OK          : {:4}  ({:.1}%)",
            shaders_ok,
            pct(shaders_ok, shaders_total)
        );
        println!(
            "  Parse FAIL        : {:4}  ({:.1}%)",
            shaders_fail,
            pct(shaders_fail, shaders_total)
        );
        println!("  Vertex shaders    : {shaders_vertex}");
        println!();
        println!("── Feature coverage (converted wallpapers) ─────────────");
        println!("  With particles    : {n_with_particles}");
        println!("  With effects      : {n_with_effects}");
        println!("  With vertex shdr  : {n_with_vert}");
        println!("  With multi-pass   : {n_multipass}");
        println!();

        if !fail_log.is_empty() {
            println!(
                "── Conversion errors ({}) ──────────────────────────────",
                fail_log.len()
            );
            for (wid, err) in fail_log.iter().take(30) {
                println!("  {:<14} {}", wid, err);
            }
            if fail_log.len() > 30 {
                println!("  ... and {} more", fail_log.len() - 30);
            }
            println!();
        }

        if !warn_counts.is_empty() {
            let mut warn_sorted: Vec<_> = warn_counts.iter().collect();
            warn_sorted.sort_by(|a, b| b.1.cmp(a.1));
            println!("── Top warning patterns ────────────────────────────────");
            for (msg, count) in warn_sorted.iter().take(20) {
                println!("  {:4}×  {}", count, msg);
            }
        }

        // ── Assertions ────────────────────────────────────────────────────────
        // These are soft targets — report but don't panic (batch test is for
        // measurement, not CI gates).
        let convert_pct = pct(n_converted, n_scene);
        let shader_pct = pct(shaders_ok, shaders_total);
        println!();
        println!("── Targets ─────────────────────────────────────────────");
        println!(
            "  Convert ≥80%: {} ({:.1}%)",
            if convert_pct >= 80.0 {
                "PASS ✓"
            } else {
                "MISS ✗"
            },
            convert_pct
        );
        println!(
            "  Shaders ≥95%: {} ({:.1}%)",
            if shader_pct >= 95.0 {
                "PASS ✓"
            } else {
                "MISS ✗"
            },
            shader_pct
        );
    }

    /// Convert a known wallpaper twice and assert the `mural.json` output is
    /// identical — verifying that conversion is deterministic.
    ///
    /// Run with: cargo test reconvert_and_diff -- --ignored --nocapture
    #[test]
    #[ignore]
    fn reconvert_and_diff() {
        // Use the first available workshop wallpaper as test input.
        let workshop_dirs = [
            "/home/peter/.steam/steam/steamapps/workshop/content/431960",
            "/home/peter/.local/share/Steam/steamapps/workshop/content/431960",
        ];
        let workshop_dir = workshop_dirs
            .iter()
            .map(std::path::Path::new)
            .find(|p| p.exists());
        let workshop_dir = match workshop_dir {
            Some(d) => d,
            None => {
                println!("No workshop dir found, skipping.");
                return;
            }
        };

        // Pick the first scene wallpaper available.
        let test_path = std::fs::read_dir(workshop_dir)
            .expect("read workshop dir")
            .flatten()
            .filter(|e| {
                let proj = e.path().join("project.json");
                if !proj.exists() {
                    return false;
                }
                let raw = std::fs::read_to_string(&proj).unwrap_or_default();
                let v: serde_json::Value = serde_json::from_str(&raw).unwrap_or_default();
                v.get("type").and_then(|t| t.as_str()) == Some("scene")
            })
            .map(|e| e.path())
            .next();

        let test_path = match test_path {
            Some(p) => p,
            None => {
                println!("No scene wallpaper found, skipping.");
                return;
            }
        };

        println!("Testing determinism with: {}", test_path.display());

        // Convert twice.
        // The second conversion replaces the first's directory, so read the
        // first manifest before converting again.
        let r1 = convert_wallpaper(&test_path).expect("first conversion failed");
        let m1 = std::fs::read_to_string(std::path::Path::new(&r1.path).join("mural.json"))
            .expect("read first mural.json");
        let r2 = convert_wallpaper(&test_path).expect("second conversion failed");
        let m2 = std::fs::read_to_string(std::path::Path::new(&r2.path).join("mural.json"))
            .expect("read second mural.json");

        // Parse and re-serialize to normalise key ordering; the source link
        // carries the conversion time.
        let mut v1: serde_json::Value = serde_json::from_str(&m1).expect("parse first mural.json");
        let mut v2: serde_json::Value = serde_json::from_str(&m2).expect("parse second mural.json");
        v1.as_object_mut().map(|o| o.remove("source"));
        v2.as_object_mut().map(|o| o.remove("source"));

        if v1 == v2 {
            println!("✓  mural.json is identical across both conversions");
        } else {
            println!("✗  mural.json differs between conversions");
            println!("  Pass 1 path: {}", r1.path);
            println!("  Pass 2 path: {}", r2.path);
            // Show a brief diff of the serialised forms
            let s1 = serde_json::to_string_pretty(&v1).unwrap_or_default();
            let s2 = serde_json::to_string_pretty(&v2).unwrap_or_default();
            for (i, (l1, l2)) in s1.lines().zip(s2.lines()).enumerate() {
                if l1 != l2 {
                    println!("  line {:4}: {:?}  !=  {:?}", i + 1, l1, l2);
                }
            }
            panic!("Conversion is not deterministic — mural.json differs");
        }

        // Compare warning sets (order may vary — compare as sorted sets).
        let mut w1 = r1.warnings.clone();
        w1.sort();
        let mut w2 = r2.warnings.clone();
        w2.sort();
        assert_eq!(w1, w2, "Warning sets differ between conversions");

        // Clean up
        std::fs::remove_dir_all(&r1.path).ok();
        std::fs::remove_dir_all(&r2.path).ok();

        println!("✓  Warnings are identical across both conversions");
        println!("✓  Conversion is deterministic");
    }

    /// Lean batch scan: convert every scene wallpaper and rank failure/warning
    /// patterns. Output is isolated to a temp XDG_DATA_HOME (the real created/
    /// dir is never touched), each conversion dir is removed immediately, and
    /// progress is flushed to /tmp/mural-scan-progress.log per wallpaper so the
    /// run can be polled. The ranked report is written to /tmp/mural-scan-report.txt.
    ///
    /// Run with: cargo test scan_conversions -- --ignored --nocapture
    #[test]
    #[ignore]
    fn scan_conversions() {
        use std::collections::BTreeMap;
        use std::io::Write as _;

        // Normalise a message into a grouping key: collapse single-quoted spans
        // to 'X', runs of digits to #, then truncate. Groups e.g.
        // "Effect 'foo' (bar.json): parse error: ..." with its siblings.
        fn norm(s: &str) -> String {
            let mut out = String::with_capacity(s.len());
            let mut in_q = false;
            let mut prev_digit = false;
            for c in s.chars() {
                if c == '\'' {
                    if !in_q {
                        out.push_str("'X");
                        in_q = true;
                    } else {
                        out.push('\'');
                        in_q = false;
                    }
                    prev_digit = false;
                    continue;
                }
                if in_q {
                    continue;
                }
                if c.is_ascii_digit() {
                    if !prev_digit {
                        out.push('#');
                        prev_digit = true;
                    }
                    continue;
                }
                prev_digit = false;
                out.push(c);
            }
            out.chars().take(100).collect()
        }

        // Isolate all conversion output under a temp XDG_DATA_HOME.
        let out_home = std::path::Path::new("/tmp/mural-scan-home");
        std::fs::remove_dir_all(out_home).ok();
        std::fs::create_dir_all(out_home).ok();
        std::env::set_var("XDG_DATA_HOME", out_home);

        let workshop_dirs = [
            "/home/peter/.steam/steam/steamapps/workshop/content/431960",
            "/home/peter/.local/share/Steam/steamapps/workshop/content/431960",
        ];
        let workshop_dir = workshop_dirs
            .iter()
            .map(std::path::Path::new)
            .find(|p| p.exists());
        let workshop_dir = match workshop_dir {
            Some(d) => d,
            None => {
                println!("No workshop dir found, skipping.");
                return;
            }
        };

        let mut log = std::fs::File::create("/tmp/mural-scan-progress.log").expect("create log");

        let mut entries: Vec<_> = std::fs::read_dir(workshop_dir)
            .expect("read workshop")
            .flatten()
            .collect();
        entries.sort_by_key(|e| e.file_name());

        let mut n_scene = 0usize;
        let mut n_ok = 0usize;
        let mut n_warn = 0usize;
        let mut n_fail = 0usize;
        let mut fail_pat: BTreeMap<String, (usize, String)> = BTreeMap::new();
        let mut warn_pat: BTreeMap<String, (usize, String)> = BTreeMap::new();
        let mut fail_list: Vec<(String, String)> = Vec::new();

        for entry in &entries {
            let we_dir = entry.path();
            let wid = entry.file_name().to_string_lossy().to_string();
            let proj = we_dir.join("project.json");
            if !proj.exists() {
                continue;
            }
            let raw = std::fs::read_to_string(&proj).unwrap_or_default();
            let wtype = serde_json::from_str::<serde_json::Value>(&raw)
                .ok()
                .and_then(|v| {
                    v.get("type")
                        .and_then(|t| t.as_str())
                        .map(|s| s.to_lowercase())
                })
                .unwrap_or_default();
            if wtype != "scene" {
                continue;
            }
            n_scene += 1;

            match convert_wallpaper(&we_dir) {
                Ok(r) => {
                    if r.warnings.is_empty() {
                        n_ok += 1;
                    } else {
                        n_warn += 1;
                        for w in &r.warnings {
                            fail_or_warn(&mut warn_pat, &norm(w), &wid);
                        }
                    }
                    std::fs::remove_dir_all(&r.path).ok();
                    writeln!(log, "[{n_scene}] OK   {wid}").ok();
                }
                Err(e) => {
                    n_fail += 1;
                    let first = e.to_string().lines().next().unwrap_or("?").to_string();
                    fail_or_warn(&mut fail_pat, &norm(&first), &wid);
                    fail_list.push((wid.clone(), first.clone()));
                    writeln!(log, "[{n_scene}] FAIL {wid}: {first}").ok();
                }
            }
            log.flush().ok();
        }

        // Build the ranked report.
        let mut rep = String::new();
        let pct = |a: usize, b: usize| {
            if b == 0 {
                0.0
            } else {
                a as f64 / b as f64 * 100.0
            }
        };
        rep.push_str("=== Mural WE Scene Conversion Scan ===\n\n");
        rep.push_str(&format!("Scene wallpapers : {n_scene}\n"));
        rep.push_str(&format!(
            "  OK (clean)     : {n_ok:4}  ({:.1}%)\n",
            pct(n_ok, n_scene)
        ));
        rep.push_str(&format!(
            "  OK (warnings)  : {n_warn:4}  ({:.1}%)\n",
            pct(n_warn, n_scene)
        ));
        rep.push_str(&format!(
            "  FAILED         : {n_fail:4}  ({:.1}%)\n",
            pct(n_fail, n_scene)
        ));
        rep.push_str(&format!(
            "  → Converted    : {}/{n_scene}  ({:.1}%)\n\n",
            n_ok + n_warn,
            pct(n_ok + n_warn, n_scene)
        ));

        let rank = |m: &BTreeMap<String, (usize, String)>| {
            let mut v: Vec<_> = m
                .iter()
                .map(|(k, (c, ex))| (k.clone(), *c, ex.clone()))
                .collect();
            v.sort_by(|a, b| b.1.cmp(&a.1));
            v
        };

        rep.push_str("── Failure patterns (count × pattern — example id) ──────\n");
        for (k, c, ex) in rank(&fail_pat) {
            rep.push_str(&format!("  {c:4}×  {k}   [{ex}]\n"));
        }
        rep.push_str("\n── Warning patterns (count × pattern — example id) ──────\n");
        for (k, c, ex) in rank(&warn_pat) {
            rep.push_str(&format!("  {c:4}×  {k}   [{ex}]\n"));
        }
        rep.push_str(&format!("\n── All failures ({}) ──────\n", fail_list.len()));
        for (wid, msg) in &fail_list {
            rep.push_str(&format!("  {wid:<14} {msg}\n"));
        }

        std::fs::write("/tmp/mural-scan-report.txt", &rep).ok();
        println!("{rep}");
        println!("SCAN COMPLETE — report at /tmp/mural-scan-report.txt");
    }

    fn fail_or_warn(
        m: &mut std::collections::BTreeMap<String, (usize, String)>,
        key: &str,
        wid: &str,
    ) {
        m.entry(key.to_string())
            .and_modify(|(c, _)| *c += 1)
            .or_insert((1, wid.to_string()));
    }

    /// The outer fragment preamble that `scene_harness.html buildShaderProg`
    /// prepends to every converted shader layer. Kept byte-identical so offline
    /// validation matches the runtime's GLSL ES 3.00 compile environment.
    const HARNESS_FRAG_PREAMBLE: &str = "\
#version 300 es\n\
precision highp float;\n\
in vec2 vUv;\n\
uniform float iTime;\n\
uniform vec2  iResolution;\n\
uniform vec2  iMouse;\n\
uniform float iAudioBass;\n\
uniform float iAudioMid;\n\
uniform float iAudioHigh;\n\
uniform float iAudioAmplitude;\n\
uniform float iAudioBands[32];\n\
uniform float g_AudioSpectrum[32];\n\
uniform sampler2D iChannel0;\n\
uniform sampler2D iChannel1;\n\
uniform sampler2D iChannel2;\n\
uniform sampler2D iChannel3;\n\
uniform vec2 g_Texture0Resolution;\n\
uniform vec2 g_Texture1Resolution;\n\
uniform vec2 g_Texture2Resolution;\n\
uniform vec2 g_Texture3Resolution;\n\
uniform float g_Alpha;\n\
uniform float g_UserAlpha;\n\
uniform float g_Daytime;\n";

    /// Build the `uniform <type> <name>;` declarations for a property set,
    /// matching the harness `propDeclsForLayer`. Deduped by uniform name.
    fn shader_prop_decls(
        props: &std::collections::HashMap<String, crate::wallpaper::manifest::PropertyDef>,
        seen: &mut std::collections::HashSet<String>,
    ) -> String {
        let mut out = String::new();
        // Deterministic order for reproducibility.
        let mut keys: Vec<&String> = props.keys().collect();
        keys.sort();
        for key in keys {
            let p = &props[key];
            if let (Some(t), Some(n)) = (p.glsl_type(), p.uniform_name(key)) {
                if seen.insert(n.clone()) {
                    out.push_str(&format!("uniform {t} {n};\n"));
                }
            }
        }
        out
    }

    /// Compile a fully-assembled fragment shader with glslangValidator (ES 3.00
    /// front-end). Returns (ok, combined_output).
    fn glslang_validate(full_src: &str, tag: &str) -> (bool, String) {
        use std::process::Command;
        let tmp = std::env::temp_dir().join(format!("mural-val-{}-{tag}.frag", std::process::id()));
        if std::fs::write(&tmp, full_src).is_err() {
            return (false, "write temp failed".into());
        }
        let out = crate::system::host_command::command("glslangValidator")
            .args(["-S", "frag", tmp.to_str().unwrap()])
            .output();
        std::fs::remove_file(&tmp).ok();
        match out {
            Ok(o) => {
                let combined = format!(
                    "{}{}",
                    String::from_utf8_lossy(&o.stdout),
                    String::from_utf8_lossy(&o.stderr)
                );
                // glslang front-end returns 0 even on some errors in older builds;
                // treat presence of "ERROR:" as failure too.
                let ok = o.status.success() && !combined.contains("ERROR:");
                (ok, combined)
            }
            Err(e) => (false, format!("glslang spawn failed: {e}")),
        }
    }

    /// Normalise a glslang error line into a grouping key: strip line:col, quoted
    /// identifiers, and digits so similar errors across wallpapers group together.
    fn norm_glslang_err(s: &str) -> String {
        // Take the most informative ERROR line.
        let line = s
            .lines()
            .find(|l| {
                l.contains("ERROR:")
                    && !l.contains("compilation errors")
                    && !l.contains("compilation terminated")
            })
            .or_else(|| s.lines().find(|l| l.contains("ERROR:")))
            .unwrap_or("")
            .trim();
        let mut out = String::new();
        let mut in_q = false;
        let mut prev_digit = false;
        for c in line.chars() {
            if c == '\'' {
                if !in_q {
                    out.push_str("'X");
                    in_q = true;
                } else {
                    out.push('\'');
                    in_q = false;
                }
                prev_digit = false;
                continue;
            }
            if in_q {
                continue;
            }
            if c.is_ascii_digit() {
                if !prev_digit {
                    out.push('#');
                    prev_digit = true;
                }
                continue;
            }
            prev_digit = false;
            out.push(c);
        }
        out.chars().take(110).collect()
    }

    /// Convert every scene wallpaper, assemble every shader exactly as the runtime
    /// does, and compile-check it with glslangValidator (GLSL ES 3.00). Reports the
    /// real shader compile success rate and a ranked error histogram. Failing
    /// assembled shaders are saved under /tmp/mural-shader-fails/ for inspection.
    ///
    /// Limit the sample with MURAL_SCAN_LIMIT=N (0/unset = all scene wallpapers).
    ///
    /// Run with: cargo test validate_shaders -- --ignored --nocapture
    #[test]
    #[ignore]
    fn validate_shaders() {
        use crate::wallpaper::manifest::{LayerType, MuralManifest};
        use std::collections::{BTreeMap, HashSet};
        use std::io::Write as _;

        // Isolate conversion output under a temp XDG_DATA_HOME.
        let out_home = std::path::Path::new("/tmp/mural-val-home");
        std::fs::remove_dir_all(out_home).ok();
        std::fs::create_dir_all(out_home).ok();
        std::env::set_var("XDG_DATA_HOME", out_home);

        let fails_dir = std::path::Path::new("/tmp/mural-shader-fails");
        std::fs::remove_dir_all(fails_dir).ok();
        std::fs::create_dir_all(fails_dir).ok();

        let limit: usize = std::env::var("MURAL_SCAN_LIMIT")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);

        let workshop_dirs = [
            "/home/peter/.steam/steam/steamapps/workshop/content/431960",
            "/home/peter/.local/share/Steam/steamapps/workshop/content/431960",
        ];
        let workshop_dir = workshop_dirs
            .iter()
            .map(std::path::Path::new)
            .find(|p| p.exists());
        let workshop_dir = match workshop_dir {
            Some(d) => d,
            None => {
                println!("No workshop dir found, skipping.");
                return;
            }
        };

        let mut log = std::fs::File::create("/tmp/mural-val-progress.log").expect("log");
        let mut entries: Vec<_> = std::fs::read_dir(workshop_dir)
            .expect("read")
            .flatten()
            .collect();
        entries.sort_by_key(|e| e.file_name());

        let mut n_wp = 0usize; // scene wallpapers processed
        let mut n_wp_convert_fail = 0usize;
        let mut n_shaders = 0usize;
        let mut n_ok = 0usize;
        let mut n_bad = 0usize;
        let mut err_hist: BTreeMap<String, (usize, String)> = BTreeMap::new();

        for entry in &entries {
            if limit != 0 && n_wp >= limit {
                break;
            }
            let we_dir = entry.path();
            let wid = entry.file_name().to_string_lossy().to_string();
            let proj = we_dir.join("project.json");
            if !proj.exists() {
                continue;
            }
            let raw = std::fs::read_to_string(&proj).unwrap_or_default();
            let wtype = serde_json::from_str::<serde_json::Value>(&raw)
                .ok()
                .and_then(|v| {
                    v.get("type")
                        .and_then(|t| t.as_str())
                        .map(|s| s.to_lowercase())
                })
                .unwrap_or_default();
            if wtype != "scene" {
                continue;
            }
            n_wp += 1;

            let r = match convert_wallpaper(&we_dir) {
                Ok(r) => r,
                Err(_) => {
                    n_wp_convert_fail += 1;
                    writeln!(log, "[{n_wp}] CONVFAIL {wid}").ok();
                    log.flush().ok();
                    continue;
                }
            };
            let dir = std::path::PathBuf::from(&r.path);
            let manifest: MuralManifest = match std::fs::read_to_string(dir.join("mural.json"))
                .ok()
                .and_then(|s| serde_json::from_str(&s).ok())
            {
                Some(m) => m,
                None => {
                    std::fs::remove_dir_all(&dir).ok();
                    continue;
                }
            };

            let mut wp_bad = 0usize;
            for layer in &manifest.layers {
                if layer.layer_type != LayerType::Shader && layer.layer_type != LayerType::Particle
                {
                    continue;
                }
                // Collect (file, extra props) for the main src + each pass.
                let mut targets: Vec<(
                    String,
                    &std::collections::HashMap<String, crate::wallpaper::manifest::PropertyDef>,
                )> = Vec::new();
                if let Some(src) = &layer.src {
                    targets.push((src.clone(), &layer.properties));
                }
                for pass in &layer.passes {
                    targets.push((pass.src.clone(), &pass.properties));
                }

                for (file, pass_props) in targets {
                    let body = match std::fs::read_to_string(dir.join(&file)) {
                        Ok(b) => b,
                        Err(_) => continue,
                    };
                    n_shaders += 1;

                    let mut seen = HashSet::new();
                    let mut decls = shader_prop_decls(&layer.properties, &mut seen);
                    decls.push_str(&shader_prop_decls(pass_props, &mut seen));
                    let full = format!("{HARNESS_FRAG_PREAMBLE}{decls}{body}");

                    let tag = format!("{wid}_{}", file.replace(['/', '.'], "_"));
                    let (ok, errout) = glslang_validate(&full, &tag);
                    if ok {
                        n_ok += 1;
                    } else {
                        n_bad += 1;
                        wp_bad += 1;
                        let key = norm_glslang_err(&errout);
                        err_hist
                            .entry(key)
                            .and_modify(|(c, _)| *c += 1)
                            .or_insert((1, format!("{wid}/{file}")));
                        // Save the failing assembled shader + error for inspection.
                        let safe = format!("{wid}__{}", file.replace('/', "_"));
                        std::fs::write(fails_dir.join(format!("{safe}.frag")), &full).ok();
                        std::fs::write(fails_dir.join(format!("{safe}.err")), &errout).ok();
                    }
                }
            }
            writeln!(log, "[{n_wp}] {wid}  shaders_bad={wp_bad}").ok();
            log.flush().ok();
            std::fs::remove_dir_all(&dir).ok();
        }

        let pct = |a: usize, b: usize| {
            if b == 0 {
                0.0
            } else {
                a as f64 / b as f64 * 100.0
            }
        };
        let mut rep = String::new();
        rep.push_str("=== Mural Shader ES-3.00 Validation (glslangValidator) ===\n\n");
        rep.push_str(&format!("Scene wallpapers     : {n_wp}\n"));
        rep.push_str(&format!("  convert failures   : {n_wp_convert_fail}\n"));
        rep.push_str(&format!("Shaders validated    : {n_shaders}\n"));
        rep.push_str(&format!(
            "  compile OK         : {n_ok:5}  ({:.1}%)\n",
            pct(n_ok, n_shaders)
        ));
        rep.push_str(&format!(
            "  compile FAIL       : {n_bad:5}  ({:.1}%)\n\n",
            pct(n_bad, n_shaders)
        ));

        let mut ranked: Vec<_> = err_hist
            .iter()
            .map(|(k, (c, ex))| (k.clone(), *c, ex.clone()))
            .collect();
        ranked.sort_by(|a, b| b.1.cmp(&a.1));
        rep.push_str("── glslang error patterns (count × pattern — example) ──\n");
        for (k, c, ex) in &ranked {
            rep.push_str(&format!("  {c:4}×  {k}\n          e.g. {ex}\n"));
        }

        std::fs::write("/tmp/mural-val-report.txt", &rep).ok();
        println!("{rep}");
        println!("Failing shaders saved to {}", fails_dir.display());
        println!("VALIDATE COMPLETE");
    }
}

#[cfg(test)]
mod conversion_note_tests {
    use super::is_conversion_note;

    #[test]
    fn diagnostics_are_notes_and_losses_are_not() {
        assert!(is_conversion_note(
            "Effect 'x' pass 0 (a.frag): vertex shader inlined for varyings: v_Bounds"
        ));
        assert!(is_conversion_note("Effect 'x' pass 0 (a.frag): Remaining g_* uniforms (g_Point0) — check if they need manual mapping"));
        assert!(is_conversion_note(
            "Particle 'Rain': converted 51 particles (lifetime 0.8–0.8s) — JS particle system"
        ));
        assert!(is_conversion_note("Object 'iris': visibility controlled by property 'eyes' — using default state; runtime show/hide requires manual wiring"));
        assert!(!is_conversion_note("Effect texture '_rt_coc_fullscreen' (iChannel1) not found in pkg or WE assets — skipped"));
        assert!(!is_conversion_note(
            "Object 'Rays': unrecognized object type, skipped"
        ));
        assert!(!is_conversion_note("Camera shake roughness 0.29 is not modelled (measured only at 0); using a smooth shake"));
        assert!(!is_conversion_note(
            "Particle 'Ember': 2 event-driven child system(s) not converted"
        ));
    }
}
