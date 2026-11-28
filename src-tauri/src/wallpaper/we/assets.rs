//! WE asset detection and GLSL #include resolution.
//!
//! This module provides:
//! - `find_we_assets_dir()` — locates the Wallpaper Engine shader asset library
//!   on disk so that `#include` directives in WE GLSL shaders can be resolved.
//! - `resolve_includes()` — recursively resolves `#include "..."` directives in
//!   GLSL source, falling back to bundled header stubs when the file is absent.
//!
//! ## Bundled fallbacks
//!
//! Wallpaper Engine ships several shared GLSL headers under its asset tree
//! (`assets/shaders/`).  The bundled constants below mirror the portions of
//! those headers that are most commonly `#include`d by community wallpapers.
//! They are used automatically when the actual WE installation cannot be found.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

// ── Bundled fallback GLSL headers ─────────────────────────────────────────────

/// `common.h` — basic utility macros and constants.
pub const COMMON_H: &str = r"
#ifndef COMMON_H
#define COMMON_H

#define M_PI 3.14159265358979323846
#define M_2PI 6.28318530717958647692
#define M_SQRT2 1.41421356237309504880

float saturate(float v) { return clamp(v, 0.0, 1.0); }
vec2  saturate(vec2  v) { return clamp(v, 0.0, 1.0); }
vec3  saturate(vec3  v) { return clamp(v, 0.0, 1.0); }
vec4  saturate(vec4  v) { return clamp(v, 0.0, 1.0); }

float lerp(float a, float b, float t) { return mix(a, b, t); }
vec2  lerp(vec2  a, vec2  b, float t) { return mix(a, b, t); }
vec3  lerp(vec3  a, vec3  b, float t) { return mix(a, b, t); }
vec4  lerp(vec4  a, vec4  b, float t) { return mix(a, b, t); }

#endif // COMMON_H
";

/// `common_blending.h` — standard photoshop-style blend mode helpers.
pub const COMMON_BLENDING_H: &str = r"
#ifndef COMMON_BLENDING_H
#define COMMON_BLENDING_H

vec3 BlendNormal(vec3 base, vec3 blend) { return blend; }
vec3 BlendNormal(vec3 base, vec3 blend, float opacity) {
    return mix(base, BlendNormal(base, blend), opacity);
}

vec3 BlendMultiply(vec3 base, vec3 blend) { return base * blend; }
vec3 BlendMultiply(vec3 base, vec3 blend, float opacity) {
    return mix(base, BlendMultiply(base, blend), opacity);
}

vec3 BlendScreen(vec3 base, vec3 blend) {
    return 1.0 - (1.0 - base) * (1.0 - blend);
}
vec3 BlendScreen(vec3 base, vec3 blend, float opacity) {
    return mix(base, BlendScreen(base, blend), opacity);
}

vec3 BlendOverlay(vec3 base, vec3 blend) {
    return mix(
        2.0 * base * blend,
        1.0 - 2.0 * (1.0 - base) * (1.0 - blend),
        step(0.5, base)
    );
}
vec3 BlendOverlay(vec3 base, vec3 blend, float opacity) {
    return mix(base, BlendOverlay(base, blend), opacity);
}

vec3 BlendAdd(vec3 base, vec3 blend) { return min(base + blend, 1.0); }
vec3 BlendAdd(vec3 base, vec3 blend, float opacity) {
    return mix(base, BlendAdd(base, blend), opacity);
}

vec3 BlendLighten(vec3 base, vec3 blend) { return max(base, blend); }
vec3 BlendDarken(vec3 base, vec3 blend) { return min(base, blend); }

float BlendSoftLight(float base, float blend) {
    return (blend < 0.5)
        ? (2.0 * base * blend + base * base * (1.0 - 2.0 * blend))
        : (sqrt(base) * (2.0 * blend - 1.0) + 2.0 * base * (1.0 - blend));
}
vec3 BlendSoftLight(vec3 base, vec3 blend) {
    return vec3(
        BlendSoftLight(base.r, blend.r),
        BlendSoftLight(base.g, blend.g),
        BlendSoftLight(base.b, blend.b)
    );
}

#endif // COMMON_BLENDING_H
";

/// `common_perspective.h` — UV distortion / perspective helpers.
pub const COMMON_PERSPECTIVE_H: &str = r"
#ifndef COMMON_PERSPECTIVE_H
#define COMMON_PERSPECTIVE_H

// Barrel / pincushion distortion.
// strength > 0 => barrel, strength < 0 => pincushion.
vec2 BarrelDistort(vec2 uv, float strength) {
    vec2 cc = uv - 0.5;
    float dist = dot(cc, cc);
    return uv + cc * dist * strength;
}

// Perspective quad warp — maps unit quad corners to arbitrary quad.
// p0-p3: corners in CCW order starting from bottom-left.
vec2 PerspectiveWarp(vec2 uv,
                     vec2 p0, vec2 p1, vec2 p2, vec2 p3) {
    // Bilinear interpolation as a lightweight stand-in.
    vec2 bot = mix(p0, p1, uv.x);
    vec2 top = mix(p3, p2, uv.x);
    return mix(bot, top, uv.y);
}

#endif // COMMON_PERSPECTIVE_H
";

/// `common_blur.h` — fast Gaussian and box blur helpers.
pub const COMMON_BLUR_H: &str = r"
#ifndef COMMON_BLUR_H
#define COMMON_BLUR_H

// 9-tap Gaussian blur along a single axis.
// tex: sampler2D, uv: normalised coords, dir: pixel-space direction vector.
vec4 GaussianBlur9(sampler2D tex, vec2 uv, vec2 dir) {
    vec4 color = vec4(0.0);
    vec2 off1 = 1.3846153846 * dir;
    vec2 off2 = 3.2307692308 * dir;
    color += texture2D(tex, uv)               * 0.2270270270;
    color += texture2D(tex, uv + off1)        * 0.3162162162;
    color += texture2D(tex, uv - off1)        * 0.3162162162;
    color += texture2D(tex, uv + off2)        * 0.0702702703;
    color += texture2D(tex, uv - off2)        * 0.0702702703;
    return color;
}

// 5-tap box blur.
vec4 BoxBlur5(sampler2D tex, vec2 uv, vec2 dir) {
    vec4 color = vec4(0.0);
    for (int i = -2; i <= 2; i++) {
        color += texture2D(tex, uv + float(i) * dir);
    }
    return color / 5.0;
}

#endif // COMMON_BLUR_H
";

/// Map from lower-cased header filename to its bundled stub content.
fn bundled_fallbacks() -> Vec<(&'static str, &'static str)> {
    vec![
        ("common.h", COMMON_H),
        ("common_blending.h", COMMON_BLENDING_H),
        ("common_perspective.h", COMMON_PERSPECTIVE_H),
        ("common_blur.h", COMMON_BLUR_H),
    ]
}

// ── WE asset directory detection ──────────────────────────────────────────────

/// Try to locate the Wallpaper Engine GLSL asset directory.
///
/// Searches common Steam installation paths in order.  Returns the first
/// directory that looks like `<steam>/steamapps/common/wallpaper_engine/assets/shaders/`.
///
/// Returns `None` when WE is not installed or cannot be found.
pub fn find_we_assets_dir() -> Option<PathBuf> {
    let home = dirs::home_dir()?;

    let steam_roots = [
        home.join(".steam/steam"),
        home.join(".local/share/Steam"),
        home.join(".var/app/com.valvesoftware.Steam/data/Steam"),
        PathBuf::from("/usr/share/steam"),
    ];

    for root in &steam_roots {
        let candidate = root.join("steamapps/common/wallpaper_engine/assets/shaders");
        if candidate.is_dir() {
            return Some(candidate);
        }
    }
    None
}

/// Read a built-in Wallpaper Engine texture (e.g. `"util/clouds_256"`,
/// `"util/noise"`) from the installed asset library. Effect shaders reference
/// these shared textures by path; they live under `assets/materials/`, not in
/// any individual wallpaper's package, so the converter must resolve them from
/// the WE install. Returns the raw `.tex` (or `.png`) bytes, or None if the WE
/// install or the named texture cannot be found.
pub fn read_we_builtin_texture(tex_ref: &str) -> Option<Vec<u8>> {
    // find_we_assets_dir() returns `<we>/assets/shaders`; textures are siblings
    // under `<we>/assets/materials`.
    let materials = find_we_assets_dir()?.parent()?.join("materials");
    for cand in [
        format!("{}.tex", tex_ref),
        format!("{}.png", tex_ref),
        tex_ref.to_string(),
    ] {
        if let Ok(bytes) = std::fs::read(materials.join(&cand)) {
            return Some(bytes);
        }
    }
    None
}

// ── #include resolution ───────────────────────────────────────────────────────

/// Recursively resolve `#include "..."` directives in `src`.
///
/// Resolution order for each included filename:
/// 1. Relative to `base_dir` (the directory containing the source file).
/// 2. Relative to `assets_dir` (WE shader asset root) if provided.
/// 3. Bundled fallback stub if the filename (lowercased) matches a known header.
/// 4. Empty string with a warning comment if none of the above succeed.
///
/// Circular / recursive includes are detected via `visited` and silently
/// skipped to avoid infinite loops.
pub fn resolve_includes(
    src: &str,
    base_dir: &Path,
    assets_dir: Option<&Path>,
) -> (String, Vec<String>) {
    let mut visited = HashSet::new();
    let mut warnings = Vec::new();
    let result = resolve_recursive(src, base_dir, assets_dir, &mut visited, &mut warnings, 0);
    (result, warnings)
}

fn resolve_recursive(
    src: &str,
    base_dir: &Path,
    assets_dir: Option<&Path>,
    visited: &mut HashSet<PathBuf>,
    warnings: &mut Vec<String>,
    depth: usize,
) -> String {
    if depth > 32 {
        warnings.push("resolve_includes: maximum include depth (32) exceeded".to_string());
        return src.to_string();
    }

    let mut out = String::with_capacity(src.len());
    for line in src.lines() {
        let trimmed = line.trim();
        if let Some(path_str) = parse_include_directive(trimmed) {
            let content = load_include(&path_str, base_dir, assets_dir, visited, warnings, depth);
            out.push_str(&content);
            out.push('\n');
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

fn parse_include_directive(line: &str) -> Option<String> {
    // Matches: #include "path/to/file.h"  (angle-bracket form unsupported)
    let rest = line.strip_prefix("#include")?.trim();
    let inner = rest.strip_prefix('"')?.strip_suffix('"')?;
    Some(inner.to_string())
}

fn load_include(
    path_str: &str,
    base_dir: &Path,
    assets_dir: Option<&Path>,
    visited: &mut HashSet<PathBuf>,
    warnings: &mut Vec<String>,
    depth: usize,
) -> String {
    let name_lower = Path::new(path_str)
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();

    // 1. Relative to base_dir
    let rel = base_dir.join(path_str);
    if rel.is_file() {
        return read_and_recurse(
            &rel, base_dir, assets_dir, visited, warnings, depth, path_str,
        );
    }

    // 2. Relative to assets_dir
    if let Some(adir) = assets_dir {
        let abs = adir.join(path_str);
        if abs.is_file() {
            return read_and_recurse(&abs, adir, assets_dir, visited, warnings, depth, path_str);
        }
        // Also try just the filename under assets_dir
        let by_name = adir.join(&name_lower);
        if by_name.is_file() {
            return read_and_recurse(
                &by_name, adir, assets_dir, visited, warnings, depth, path_str,
            );
        }
    }

    // 3. Bundled fallback
    for (key, content) in bundled_fallbacks() {
        if name_lower == key {
            // Use a synthetic path so repeated #include of the same bundled header
            // is deduplicated just like real file includes.
            let synthetic = PathBuf::from(format!("__bundled__{}", key));
            if visited.contains(&synthetic) {
                return format!("// [mural] skipped duplicate bundled #include \"{path_str}\"\n");
            }
            visited.insert(synthetic);
            return format!("// [mural] using bundled fallback for {path_str}\n{content}\n");
        }
    }

    // 4. Not found
    warnings.push(format!(
        "Could not resolve #include \"{path_str}\" — file not found"
    ));
    format!("// [mural] unresolved #include \"{path_str}\"\n")
}

fn read_and_recurse(
    path: &Path,
    base_dir: &Path,
    assets_dir: Option<&Path>,
    visited: &mut HashSet<PathBuf>,
    warnings: &mut Vec<String>,
    depth: usize,
    label: &str,
) -> String {
    // Canonicalise to detect cycles
    let canonical = match path.canonicalize() {
        Ok(p) => p,
        Err(_) => path.to_path_buf(),
    };
    if visited.contains(&canonical) {
        return format!("// [mural] skipped circular #include \"{label}\"\n");
    }
    visited.insert(canonical);

    let content = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) => {
            warnings.push(format!("Could not read #include \"{label}\": {e}"));
            return format!("// [mural] failed to read #include \"{label}\"\n");
        }
    };

    // Recurse into the included file's own directory
    let included_base = path.parent().unwrap_or(base_dir);
    resolve_recursive(
        &content,
        included_base,
        assets_dir,
        visited,
        warnings,
        depth + 1,
    )
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_include_directive_quoted() {
        assert_eq!(
            parse_include_directive(r#"#include "common.h""#),
            Some("common.h".to_string())
        );
        assert_eq!(
            parse_include_directive(r#"#include "shaders/util.glsl""#),
            Some("shaders/util.glsl".to_string())
        );
    }

    #[test]
    fn test_parse_include_directive_non_include() {
        assert!(parse_include_directive("void main() {}").is_none());
        assert!(parse_include_directive("// #include").is_none());
        assert!(parse_include_directive("#define FOO 1").is_none());
    }

    #[test]
    fn test_bundled_fallback_common_h() {
        let (out, warnings) = resolve_includes(
            r#"#include "common.h"
void main() {}"#,
            Path::new("/nonexistent"),
            None,
        );
        assert!(warnings.is_empty(), "unexpected warnings: {warnings:?}");
        assert!(
            out.contains("saturate"),
            "bundled common.h should define saturate"
        );
        assert!(
            out.contains("void main()"),
            "rest of file should be preserved"
        );
    }

    #[test]
    fn test_bundled_fallback_blending_h() {
        let (out, _) = resolve_includes(
            r#"#include "common_blending.h""#,
            Path::new("/nonexistent"),
            None,
        );
        assert!(
            out.contains("BlendNormal"),
            "should contain blending helpers"
        );
    }

    #[test]
    fn test_unresolvable_include_emits_warning() {
        let (out, warnings) = resolve_includes(
            r#"#include "missing_file.glsl""#,
            Path::new("/nonexistent"),
            None,
        );
        assert!(!warnings.is_empty(), "should warn about missing file");
        assert!(
            out.contains("unresolved"),
            "output should mark the failed include"
        );
    }

    #[test]
    fn test_no_includes_passthrough() {
        let src = "void main() { gl_FragColor = vec4(1.0); }";
        let (out, warnings) = resolve_includes(src, Path::new("/nonexistent"), None);
        assert!(warnings.is_empty());
        // The output should contain the original code
        assert!(out.contains("gl_FragColor"));
    }

    #[test]
    fn test_bundled_perspective_and_blur() {
        let src = r#"#include "common_perspective.h"
#include "common_blur.h"
void main() {}"#;
        let (out, warnings) = resolve_includes(src, Path::new("/nonexistent"), None);
        assert!(warnings.is_empty());
        assert!(out.contains("BarrelDistort"));
        assert!(out.contains("GaussianBlur9"));
    }
}
