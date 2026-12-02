//! Shared helper utilities for WE→Mural conversion.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use super::types::WeProject;
use crate::wallpaper::manifest::MuralManifest;
use crate::wallpaper::pkg::PkgArchive;

/// Sanitize a string into a valid Mural layer ID (lowercase alphanumeric + hyphens).
pub fn sanitize_layer_id(s: &str) -> String {
    let id: String = s
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>();
    // Collapse runs of hyphens and trim
    let mut result = String::new();
    let mut last_hyphen = false;
    for c in id.chars() {
        if c == '-' {
            if !last_hyphen && !result.is_empty() {
                result.push('-');
            }
            last_hyphen = true;
        } else {
            result.push(c);
            last_hyphen = false;
        }
    }
    let result = result.trim_matches('-').to_string();
    if result.is_empty() {
        "layer".to_string()
    } else {
        result
    }
}

/// The Mural creator directory conversions are written under.
pub fn conversion_base_dir() -> Result<PathBuf> {
    Ok(dirs::data_local_dir()
        .context("Could not determine local data directory")?
        .join("mural")
        .join("created"))
}

/// Create a new directory under the Mural creator directory for the converted
/// wallpaper.  The directory name is derived from `title`.
pub fn create_conversion_dir(title: &str) -> Result<PathBuf> {
    let base = conversion_base_dir()?;
    std::fs::create_dir_all(&base).context("Failed to create creator directory")?;

    let slug: String = title
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect::<String>()
        .trim_matches('_')
        .to_lowercase()
        .to_string();
    let slug = if slug.is_empty() {
        "converted".to_string()
    } else {
        slug
    };

    // Append counter to avoid collisions
    let mut dir = base.join(&slug);
    let mut counter = 1u32;
    while dir.exists() {
        dir = base.join(format!("{}-{}", slug, counter));
        counter += 1;
    }
    std::fs::create_dir_all(&dir)
        .with_context(|| format!("Failed to create '{}'", dir.display()))?;
    Ok(dir)
}

/// Copy the preview image from the WE directory to the destination.
/// Returns the filename (for the manifest `preview` field), or `None`.
pub fn copy_preview(project: &WeProject, we_dir: &Path, dest: &Path) -> Option<String> {
    let preview_file = project.preview.as_deref().unwrap_or("preview.jpg");
    let src = we_dir.join(preview_file);
    if !src.exists() {
        return None;
    }
    let name = Path::new(preview_file)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())?;
    std::fs::copy(&src, dest.join(&name)).ok()?;
    Some(name)
}

/// Write a serialised `mural.json` to the wallpaper directory.
pub fn write_manifest(dest: &Path, manifest: &MuralManifest) -> Result<()> {
    let json = serde_json::to_string_pretty(manifest).context("Failed to serialise manifest")?;
    std::fs::write(dest.join("mural.json"), json).context("Failed to write mural.json")
}

/// Read a text file from the pkg archive first, falling back to the filesystem.
pub fn read_text_from_pkg_or_fs(pkg: &mut PkgArchive, we_dir: &Path, path: &str) -> Result<String> {
    if let Some(bytes) = pkg.read_file(path)? {
        return Ok(String::from_utf8_lossy(&bytes).into_owned());
    }
    let fs_path = we_dir.join(path);
    std::fs::read_to_string(&fs_path)
        .with_context(|| format!("Cannot read '{}' from pkg or filesystem", path))
}

pub fn read_bytes_from_pkg_or_fs(
    pkg: &mut PkgArchive,
    we_dir: &Path,
    path: &str,
) -> Result<Option<Vec<u8>>> {
    // Use stem-based fallback: WE materials often reference textures by stem
    // (e.g. "beach") while the PKG contains "materials/beach.tex"
    if let Some(bytes) = pkg.read_file_by_name_or_stem(path)? {
        return Ok(Some(bytes));
    }
    let fs_path = we_dir.join(path);
    if fs_path.exists() {
        let bytes = std::fs::read(&fs_path)
            .with_context(|| format!("Cannot read '{}' from filesystem", path))?;
        return Ok(Some(bytes));
    }
    // Also try appending .tex for WE implicit extension
    let tex_path = we_dir.join(format!("{}.tex", path));
    if tex_path.exists() {
        let bytes = std::fs::read(&tex_path)
            .with_context(|| format!("Cannot read '{}.tex' from filesystem", path))?;
        return Ok(Some(bytes));
    }
    Ok(None)
}

/// Convert a Wallpaper Engine color string ("R G B" floats in 0-1 range) to
/// a CSS hex string ("#rrggbb").
pub fn we_color_to_hex(value: &str) -> Option<String> {
    let parts: Vec<f64> = value
        .split_whitespace()
        .filter_map(|s| s.parse().ok())
        .collect();
    if parts.len() < 3 {
        return None;
    }
    let r = (parts[0].clamp(0.0, 1.0) * 255.0).round() as u8;
    let g = (parts[1].clamp(0.0, 1.0) * 255.0).round() as u8;
    let b = (parts[2].clamp(0.0, 1.0) * 255.0).round() as u8;
    Some(format!("#{:02x}{:02x}{:02x}", r, g, b))
}

/// Extract a bool from a WE `visible` field.
///
/// WE uses two forms:
/// - Plain bool: `true` / `false`
/// - Property-driven: `{"user": "<prop_name>", "value": <bool>}` — visibility
///   is controlled by a named user property at runtime.  We use the `value`
///   field (the default state) since we can't evaluate WE properties at
///   conversion time.
pub fn we_visible(v: &serde_json::Value) -> bool {
    match v {
        serde_json::Value::Bool(b) => *b,
        serde_json::Value::Object(obj) => {
            obj.get("value").and_then(|v| v.as_bool()).unwrap_or(true)
        }
        _ => true, // absent → visible by default
    }
}

/// If `v` is a property-driven visibility object (`{"user": "...", "value": bool}`),
/// push an informational warning and return the property name. Returns `None` for
/// plain bool or absent visibility.
pub fn check_prop_visibility<'a>(
    v: &'a serde_json::Value,
    obj_name: &str,
    warnings: &mut Vec<String>,
) -> Option<&'a str> {
    if let serde_json::Value::Object(obj) = v {
        if let Some(prop_name) = obj.get("user").and_then(|v| v.as_str()) {
            warnings.push(format!(
                "Object '{}': visibility controlled by property '{}' — using default \
                 state; runtime show/hide requires manual wiring",
                obj_name, prop_name
            ));
            return Some(prop_name);
        }
    }
    None
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_we_color_to_hex_basic() {
        assert_eq!(we_color_to_hex("1 0 0"), Some("#ff0000".to_string()));
        assert_eq!(we_color_to_hex("0 1 0"), Some("#00ff00".to_string()));
        assert_eq!(we_color_to_hex("0 0 1"), Some("#0000ff".to_string()));
        assert_eq!(we_color_to_hex("1 1 1"), Some("#ffffff".to_string()));
        assert_eq!(we_color_to_hex("0 0 0"), Some("#000000".to_string()));
    }

    #[test]
    fn test_we_color_to_hex_fractional() {
        // 0.5 * 255 = 127.5 → rounds to 128 = 0x80
        assert_eq!(we_color_to_hex("0.5 0.5 0.5"), Some("#808080".to_string()));
    }

    #[test]
    fn test_we_color_to_hex_clamping() {
        assert_eq!(we_color_to_hex("2.0 -0.5 0.5"), Some("#ff0080".to_string()));
    }

    #[test]
    fn test_we_color_to_hex_invalid() {
        assert_eq!(we_color_to_hex("red"), None);
        assert_eq!(we_color_to_hex("1 0"), None);
        assert_eq!(we_color_to_hex(""), None);
    }

    #[test]
    fn test_sanitize_layer_id() {
        assert_eq!(sanitize_layer_id("My Layer"), "my-layer");
        assert_eq!(sanitize_layer_id("obj-42"), "obj-42");
        assert_eq!(sanitize_layer_id("  hello  "), "hello");
        assert_eq!(sanitize_layer_id("!!!"), "layer"); // all-special → fallback
        assert_eq!(sanitize_layer_id("a--b"), "a-b"); // collapsed hyphens
    }

    #[test]
    fn test_check_prop_visibility_warns() {
        let vis = serde_json::json!({"user": "myProp", "value": false});
        let mut warnings = Vec::new();
        let prop = check_prop_visibility(&vis, "MyObject", &mut warnings);
        assert_eq!(prop, Some("myProp"));
        assert!(warnings
            .iter()
            .any(|w| w.contains("myProp") && w.contains("MyObject")));
    }

    #[test]
    fn test_check_prop_visibility_plain_bool() {
        let vis = serde_json::json!(true);
        let mut warnings = Vec::new();
        let prop = check_prop_visibility(&vis, "MyObject", &mut warnings);
        assert!(prop.is_none());
        assert!(warnings.is_empty());
    }
}
