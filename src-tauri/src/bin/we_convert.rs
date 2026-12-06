//! we_convert — headless Wallpaper Engine → Mural conversion.
//!
//! Converts each Workshop directory with the same code the app uses
//! (`we::convert_wallpaper`), then prepares the runtime harness exactly as
//! `WallpaperManager` does before launching mural-runtime, so the output can be
//! opened directly with `mural-runtime <dir>` (or mpv for video wallpapers).
//!
//! Usage:
//!   we_convert <out_base> <we_dir>...
//!
//! Output goes to `<out_base>/mural/created/<name>/` (XDG_DATA_HOME is pointed
//! at `out_base`, so nothing touches the real library). Prints one JSON object
//! per input on stdout:
//!   {"source": "...", "ok": true, "path": "...", "type": "scene", "warnings": [...]}
//!   {"source": "...", "ok": false, "error": "..."}
//!
//!   we_convert --prepare <mural_dir>...
//!
//! Re-prepares the runtime harness of already converted wallpapers from their
//! (possibly hand-edited) `mural.json`, for A/B experiments on one layer.

use std::path::{Path, PathBuf};

use mural_lib::wallpaper::manifest::{MuralManifest, WallpaperType};
use mural_lib::wallpaper::{scene_harness, shader_harness, we::convert_wallpaper};

fn prepare(manifest: &MuralManifest, dir: &Path) -> anyhow::Result<()> {
    match manifest.wallpaper_type {
        WallpaperType::Scene => scene_harness::prepare_scene_wallpaper(manifest, dir).map(|_| ()),
        WallpaperType::Shader => {
            shader_harness::prepare_shader_wallpaper(manifest, dir).map(|_| ())
        }
        WallpaperType::Web => shader_harness::prepare_web_wallpaper(manifest, dir).map(|_| ()),
        WallpaperType::Video => Ok(()),
    }
}

fn convert_one(we_dir: &Path) -> serde_json::Value {
    let source = we_dir.display().to_string();
    // The converter may panic on malformed input; report it like any failure.
    let result = std::panic::catch_unwind(|| -> anyhow::Result<_> {
        let conv = convert_wallpaper(we_dir)?;
        let dir = PathBuf::from(&conv.path);
        let manifest = MuralManifest::load(&dir)?;
        let prepared = prepare(&manifest, &dir);
        let mut warnings = conv.warnings;
        if let Err(e) = prepared {
            warnings.push(format!("harness preparation failed: {e:#}"));
        }
        let kind = format!("{:?}", manifest.wallpaper_type).to_lowercase();
        let entry = manifest.entry_path(&dir).display().to_string();
        Ok((conv.path, kind, entry, warnings))
    });
    match result {
        Ok(Ok((path, kind, entry, warnings))) => serde_json::json!({
            "source": source, "ok": true, "path": path, "type": kind,
            "entry": entry, "warnings": warnings,
        }),
        Ok(Err(e)) => serde_json::json!({"source": source, "ok": false, "error": format!("{e:#}")}),
        Err(p) => {
            let msg = p
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or_else(|| "panic".into());
            serde_json::json!({"source": source, "ok": false, "error": format!("converter panicked: {msg}")})
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() >= 3 && args[1] == "--prepare" {
        let mut failed = false;
        for dir in &args[2..] {
            let dir = Path::new(dir);
            if let Err(e) = MuralManifest::load(dir).and_then(|m| prepare(&m, dir)) {
                eprintln!("{}: {e:#}", dir.display());
                failed = true;
            }
        }
        std::process::exit(i32::from(failed));
    }
    if args.len() < 3 {
        eprintln!("Usage: we_convert <out_base> <we_dir>... | we_convert --prepare <mural_dir>...");
        std::process::exit(2);
    }
    let out_base = PathBuf::from(&args[1]);
    std::fs::create_dir_all(&out_base).expect("create out_base");
    // Route converter output (created/ under the data dir) into out_base.
    std::env::set_var("XDG_DATA_HOME", &out_base);
    std::panic::set_hook(Box::new(|_| {})); // panics are reported as JSON
    for dir in &args[2..] {
        println!("{}", convert_one(Path::new(dir)));
    }
}
