//! Convert a newly added Wallpaper Engine scene in the background, so it can
//! play natively without anyone pressing Convert.
//!
//! Only scenes are converted: videos and web wallpapers already play without
//! Wallpaper Engine. Conversions run one at a time, and a scene that already
//! has a native version is left alone (Reconvert is still a manual action).

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use super::{conversions_by_workshop_id, helpers, workshop_id_of};

/// One background conversion at a time: each is heavy on disk and CPU.
static QUEUE: Mutex<()> = Mutex::new(());

/// Whether `we_dir` is a Wallpaper Engine scene with no native version under
/// `base` yet.
pub fn needs_conversion(we_dir: &Path, base: &Path) -> bool {
    let Ok(raw) = std::fs::read_to_string(we_dir.join("project.json")) else {
        return false;
    };
    let Ok(project) = serde_json::from_str::<serde_json::Value>(raw.trim_start_matches('\u{feff}')) else {
        return false;
    };
    let is_scene = project["type"]
        .as_str()
        .is_some_and(|t| t.eq_ignore_ascii_case("scene"));
    if !is_scene {
        return false;
    }
    match workshop_id_of(we_dir) {
        Some(id) => !conversions_by_workshop_id(base).contains_key(&id),
        // Without an id the conversion could not be linked to its original.
        None => false,
    }
}

/// Start converting `we_dir` in the background if it needs it. Returns at once;
/// the outcome (and its fidelity verdict) is logged and saved in mural.json.
pub fn convert_in_background(we_dir: PathBuf) {
    let Ok(base) = helpers::conversion_base_dir() else { return };
    if !needs_conversion(&we_dir, &base) {
        return;
    }
    std::thread::spawn(move || {
        let _turn = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
        // Another queued job may have converted it meanwhile.
        if !needs_conversion(&we_dir, &base) {
            return;
        }
        log::info!("Converting {} in the background", we_dir.display());
        match super::convert_wallpaper(&we_dir) {
            Ok(r) => log::info!(
                "Background conversion of {} done: {} ({} warnings)",
                we_dir.display(),
                r.path,
                r.warnings.len()
            ),
            Err(e) => log::warn!("Background conversion of {} failed: {e:#}", we_dir.display()),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mural-auto-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn we_item(root: &Path, id: &str, kind: &str) -> PathBuf {
        let d = root.join(id);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("project.json"), format!(r#"{{"type":"{kind}","title":"t"}}"#)).unwrap();
        d
    }

    #[test]
    fn only_unconverted_scenes_are_converted() {
        let root = tmp("root");
        let base = tmp("base");
        let scene = we_item(&root, "111", "Scene");
        let video = we_item(&root, "222", "video");
        assert!(needs_conversion(&scene, &base));
        assert!(!needs_conversion(&video, &base));
        assert!(!needs_conversion(&root.join("missing"), &base));

        // Once a conversion links to 111, it is left alone.
        let conv = base.join("scene-111");
        std::fs::create_dir_all(&conv).unwrap();
        std::fs::write(
            conv.join("mural.json"),
            r#"{"version":"1","type":"web","title":"s","entry":"index.html",
               "source":{"kind":"steam_workshop","workshop_id":"111","original_path":"/w","converted_at":"t","converter":"0"}}"#,
        )
        .unwrap();
        assert!(!needs_conversion(&scene, &base));
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&base);
    }
}
