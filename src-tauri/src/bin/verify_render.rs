//! verify_render — offscreen render verification for WE→Mural conversions.
//!
//! Converts a sample of Wallpaper Engine wallpapers, writes a self-contained
//! preview harness (`__verify.html`, assets inlined as data URIs) into each
//! converted directory, and copies the original WE preview alongside it. A
//! headless browser then screenshots `__verify.html` and the output is compared
//! against `__original.jpg`.
//!
//! Usage:
//!   verify_render <workshop_dir> <out_base> [id1 id2 ...]
//!
//! With no ids, scans `workshop_dir` for scene wallpapers (cap with
//! VERIFY_LIMIT=N). `out_base` must be under $HOME so the flatpak browser
//! sandbox can read the generated files.

use std::path::{Path, PathBuf};

use mural_lib::wallpaper::manifest::{LayerType, MuralManifest, WallpaperType};
use mural_lib::wallpaper::scene_harness::generate_preview_harness;
use mural_lib::wallpaper::we::convert_wallpaper;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        eprintln!("Usage: verify_render <workshop_dir> <out_base> [id ...]");
        std::process::exit(2);
    }
    let workshop_dir = PathBuf::from(&args[1]);
    let out_base = PathBuf::from(&args[2]);
    let explicit_ids: Vec<String> = args[3..].to_vec();

    // Route converter output under out_base (must be $HOME-accessible).
    std::env::set_var("XDG_DATA_HOME", &out_base);
    std::fs::create_dir_all(&out_base).expect("create out_base");

    let limit: usize = std::env::var("VERIFY_LIMIT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(usize::MAX);

    let targets: Vec<PathBuf> = if !explicit_ids.is_empty() {
        explicit_ids
            .iter()
            .map(|id| workshop_dir.join(id))
            .collect()
    } else {
        let mut dirs: Vec<PathBuf> = std::fs::read_dir(&workshop_dir)
            .expect("read workshop_dir")
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.join("project.json").exists())
            .collect();
        dirs.sort();
        dirs
    };

    let mut records: Vec<String> = Vec::new();
    let mut n_done = 0usize;

    for we_dir in &targets {
        if n_done >= limit {
            break;
        }
        let id = we_dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();

        // Only scene wallpapers (the ones with shader render risk). When ids are
        // explicit, honour them regardless of type.
        if explicit_ids.is_empty() {
            let raw = std::fs::read_to_string(we_dir.join("project.json")).unwrap_or_default();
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
        }

        let result = match convert_wallpaper(we_dir) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("[{id}] convert failed: {e}");
                continue;
            }
        };
        let dir = PathBuf::from(&result.path);
        let manifest = match MuralManifest::load(&dir) {
            Ok(m) => m,
            Err(e) => {
                eprintln!("[{id}] manifest load failed: {e}");
                continue;
            }
        };

        let html = match generate_preview_harness(&manifest, &dir) {
            Ok(h) => h,
            Err(e) => {
                eprintln!("[{id}] harness gen failed: {e}");
                continue;
            }
        };
        if std::fs::write(dir.join("__verify.html"), &html).is_err() {
            eprintln!("[{id}] write harness failed");
            continue;
        }

        // Copy the original WE preview for side-by-side comparison.
        let orig = find_original_preview(we_dir);
        let has_orig = if let Some(src) = &orig {
            std::fs::copy(src, dir.join("__original.jpg")).is_ok()
        } else {
            false
        };

        let n_layers = manifest.layers.len();
        let n_shader = manifest
            .layers
            .iter()
            .filter(|l| matches!(l.layer_type, LayerType::Shader | LayerType::Particle))
            .count();
        let wtype = match manifest.wallpaper_type {
            WallpaperType::Scene => "scene",
            WallpaperType::Shader => "shader",
            WallpaperType::Video => "video",
            WallpaperType::Web => "web",
        };

        records.push(format!(
            "{{\"id\":\"{id}\",\"title\":{title},\"type\":\"{wtype}\",\"dir\":{dir_j},\
             \"html\":{html_j},\"has_original\":{has_orig},\"layers\":{n_layers},\
             \"shader_layers\":{n_shader},\"warnings\":{nw}}}",
            title = json_str(&manifest.title),
            dir_j = json_str(&dir.to_string_lossy()),
            html_j = json_str(&dir.join("__verify.html").to_string_lossy()),
            nw = result.warnings.len(),
        ));
        n_done += 1;
        eprintln!("[{n_done}] {id}  layers={n_layers} shader={n_shader} orig={has_orig}");
    }

    println!("[{}]", records.join(",\n"));
    eprintln!("verify_render: prepared {} wallpapers", records.len());
}

fn find_original_preview(we_dir: &Path) -> Option<PathBuf> {
    for name in ["preview.jpg", "preview.png", "preview.gif", "preview.jpeg"] {
        let p = we_dir.join(name);
        if p.exists() {
            return Some(p);
        }
    }
    None
}

fn json_str(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".to_string())
}
