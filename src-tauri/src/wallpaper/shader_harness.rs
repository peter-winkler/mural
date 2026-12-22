//! Shader harness generator for Mural native shader and web wallpapers.
//!
//! For `type: "shader"` wallpapers: generates a self-contained HTML file that
//! wraps the GLSL fragment shader in a WebGL context with the full Mural
//! runtime API (window.MuralConfig, window.MuralAudio, standard uniforms).
//!
//! For `type: "web"` wallpapers: writes a minimal lwe-compatible `project.json`.
//!
//! Both outputs are written into the wallpaper directory so that
//! linux-wallpaperengine can open them directly.

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

use super::manifest::{MuralManifest, PropertyDef};

const HARNESS_TEMPLATE: &str = include_str!("shader_harness.html");

// ── Public API ────────────────────────────────────────────────────────────────

/// Generate the full harness HTML for a Mural shader wallpaper.
///
/// Reads the GLSL source from `manifest.entry` inside `wallpaper_dir` and
/// inlines it, together with generated uniform declarations and property
/// bindings, into the WebGL harness template.
pub fn generate_harness(manifest: &MuralManifest, wallpaper_dir: &Path) -> Result<String> {
    let shader_path = manifest.entry_path(wallpaper_dir);
    let shader_source = std::fs::read_to_string(&shader_path)
        .with_context(|| format!("Failed to read shader '{}'", shader_path.display()))?;

    // Both substitutions go inside JS double-quoted string literals, so newlines
    // and backslashes must be escaped or the generated JS has a SyntaxError.
    let html = HARNESS_TEMPLATE
        .replace(
            "{{UNIFORM_DECLARATIONS}}",
            &js_string_escape(&manifest.glsl_uniform_declarations()),
        )
        .replace("{{BUFFERS_JSON}}", &build_buffers_json(manifest, wallpaper_dir)?)
        .replace("{{SHADER_SOURCE}}", &js_string_escape(&shader_source))
        .replace(
            "{{PROPERTY_UNIFORM_MAP}}",
            &build_property_uniform_map(manifest),
        )
        .replace(
            "{{PROPERTY_VALUES_JSON}}",
            &serde_json::to_string(&manifest.default_property_values())
                .unwrap_or_else(|_| "{}".to_string()),
        );

    Ok(html)
}

/// Escape a string for safe embedding inside a JavaScript double-quoted string literal.
fn js_string_escape(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\r', "\\r")
        .replace('\n', "\\n")
}

/// Prepare a Mural shader wallpaper directory for playback via linux-wallpaperengine.
///
/// Writes two files into `wallpaper_dir`:
/// - `__mural_harness.html` — generated WebGL harness with inlined shader
/// - `project.json`         — lwe-compatible manifest pointing at the harness
///
/// Returns the wallpaper directory path, which can be passed to lwe unchanged.
pub fn prepare_shader_wallpaper(manifest: &MuralManifest, wallpaper_dir: &Path) -> Result<PathBuf> {
    let html = generate_harness(manifest, wallpaper_dir)?;

    std::fs::write(wallpaper_dir.join("__mural_harness.html"), &html)
        .context("Failed to write __mural_harness.html")?;

    let project_json = lwe_project_json(&manifest.title, "__mural_harness.html");
    std::fs::write(wallpaper_dir.join("project.json"), &project_json)
        .context("Failed to write project.json for shader wallpaper")?;

    log::debug!("Shader harness written to '{}'", wallpaper_dir.display());
    Ok(wallpaper_dir.to_path_buf())
}

/// Prepare a Mural web wallpaper directory for playback via linux-wallpaperengine.
///
/// Writes a `project.json` into `wallpaper_dir` pointing at `manifest.entry`.
/// Returns the wallpaper directory path.
pub fn prepare_web_wallpaper(manifest: &MuralManifest, wallpaper_dir: &Path) -> Result<PathBuf> {
    let project_json = lwe_project_json(&manifest.title, &manifest.entry);
    std::fs::write(wallpaper_dir.join("project.json"), &project_json)
        .context("Failed to write project.json for web wallpaper")?;

    log::debug!("Web project.json written to '{}'", wallpaper_dir.display());
    Ok(wallpaper_dir.to_path_buf())
}

// ── Helpers ───────────────────────────────────────────────────────────────────

/// Build a minimal lwe-compatible `project.json` string.
fn lwe_project_json(title: &str, entry_file: &str) -> String {
    serde_json::json!({
        "title": title,
        "type": "web",
        "file": entry_file,
    })
    .to_string()
}

/// Build the JS property uniform descriptor object literal used in the harness.
///
/// Produces:
/// ```js
/// {
///   "speed": { name: "uSpeed", type: "float" },
///   "tint":  { name: "uTint",  type: "vec3"  },
/// }
/// ```
fn build_property_uniform_map(manifest: &MuralManifest) -> String {
    let entries: Vec<String> = manifest
        .properties
        .iter()
        .filter_map(|(key, prop)| {
            let glsl_type = prop.glsl_type()?;
            let uniform_name = prop.uniform_name(key)?;

            let key_json = serde_json::to_string(key).unwrap();
            let name_json = serde_json::to_string(&uniform_name).unwrap();
            let type_json = serde_json::to_string(glsl_type).unwrap();

            let options_field = if let PropertyDef::Select { options, .. } = prop {
                let vals: Vec<String> = options
                    .iter()
                    .map(|o| serde_json::to_string(&o.value).unwrap())
                    .collect();
                format!(", options: [{}]", vals.join(", "))
            } else {
                String::new()
            };

            Some(format!(
                "  {}: {{ name: {}, type: {}{} }}",
                key_json, name_json, type_json, options_field
            ))
        })
        .collect();

    format!("{{\n{}\n}}", entries.join(",\n"))
}

/// Build the JS array literal describing the manifest's `buffers`, each with
/// its GLSL source inlined.
///
/// A buffer's name becomes a sampler uniform in every pass, so it must be a
/// plain GLSL identifier that no built-in or other buffer already uses.
fn build_buffers_json(manifest: &MuralManifest, wallpaper_dir: &Path) -> Result<String> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::with_capacity(manifest.buffers.len());
    for b in &manifest.buffers {
        let mut chars = b.name.chars();
        let ident = matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_')
            && chars.all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !ident || b.name.starts_with("gl_") || b.name.contains("__") {
            anyhow::bail!("Buffer name '{}' is not a usable GLSL identifier", b.name);
        }
        if !seen.insert(b.name.as_str()) {
            anyhow::bail!("Buffer name '{}' is used twice", b.name);
        }
        if let Some([w, h]) = b.size {
            if w == 0 || h == 0 || w > 8192 || h > 8192 {
                anyhow::bail!("Buffer '{}' has an unusable size {w}x{h}", b.name);
            }
        }
        let path = wallpaper_dir.join(&b.entry);
        let source = std::fs::read_to_string(&path)
            .with_context(|| format!("Failed to read buffer shader '{}'", path.display()))?;
        out.push(serde_json::json!({
            "name": b.name,
            "source": source,
            "size": b.size,
            "scale": b.scale,
            "float": b.float,
            "linear": b.linear,
        }));
    }
    // JSON is a valid JS literal; only a closing script tag could end the block early.
    Ok(serde_json::to_string(&out)?.replace("</", "<\\/"))
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wallpaper::manifest::{SelectOption, VideoFit, WallpaperType};
    use std::collections::HashMap;

    fn shader_manifest() -> MuralManifest {
        MuralManifest {
            version: "1".to_string(),
            wallpaper_type: WallpaperType::Shader,
            title: "Test Shader".to_string(),
            description: String::new(),
            author: String::new(),
            tags: vec![],
            entry: "main.glsl".to_string(),
            preview: None,
            audio: false,
            audio_gain: None,
            scene_size: None,
            legacy_bloom: None,
            camera_shake: None,
            camera_zoom: None,
            camera_path: None,
            hdr: false,
            media: false,
            disable_dmabuf: false,
            script_layers: Vec::new(),
            user_properties: Default::default(),
            properties: HashMap::new(),
            loop_video: true,
            fit: VideoFit::Cover,
            muted: false,
            layers: vec![],
            groups: vec![],
            property_groups: vec![],
            buffers: vec![],
            source: None,
        }
    }

    #[test]
    fn test_lwe_project_json() {
        let json = lwe_project_json("My Shader", "__mural_harness.html");
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["type"], "web");
        assert_eq!(v["file"], "__mural_harness.html");
        assert_eq!(v["title"], "My Shader");
    }

    #[test]
    fn test_property_uniform_map_empty() {
        let map = build_property_uniform_map(&shader_manifest());
        assert_eq!(map, "{\n\n}");
    }

    #[test]
    fn test_property_uniform_map_slider() {
        let mut m = shader_manifest();
        m.properties.insert(
            "speed".to_string(),
            PropertyDef::Slider {
                label: "Speed".to_string(),
                default: 1.0,
                min: 0.0,
                max: 5.0,
                step: None,
                uniform: None,
            },
        );
        let map = build_property_uniform_map(&m);
        assert!(map.contains(r#""speed""#));
        assert!(map.contains(r#"name: "uSpeed""#));
        assert!(map.contains(r#""float""#));
    }

    #[test]
    fn test_property_uniform_map_select() {
        let mut m = shader_manifest();
        m.properties.insert(
            "mode".to_string(),
            PropertyDef::Select {
                label: "Mode".to_string(),
                default: "fast".to_string(),
                options: vec![
                    SelectOption {
                        value: "fast".to_string(),
                        label: "Fast".to_string(),
                    },
                    SelectOption {
                        value: "slow".to_string(),
                        label: "Slow".to_string(),
                    },
                ],
                uniform: None,
                numeric: false,
            },
        );
        let map = build_property_uniform_map(&m);
        assert!(map.contains("options: [\"fast\", \"slow\"]"));
        assert!(map.contains(r#""int""#));
    }

    #[test]
    fn test_generate_harness_inlines_shader() {
        let dir = std::env::temp_dir().join("mural_harness_test");
        std::fs::create_dir_all(&dir).unwrap();

        let glsl = "void main() { gl_FragColor = vec4(1.0); }";
        std::fs::write(dir.join("main.glsl"), glsl).unwrap();

        let html = generate_harness(&shader_manifest(), &dir).unwrap();

        assert!(html.contains(glsl), "shader source not inlined");
        assert!(html.contains("iTime"), "iTime uniform missing");
        assert!(html.contains("iResolution"), "iResolution uniform missing");
        assert!(
            !html.contains("{{SHADER_SOURCE}}"),
            "placeholder not replaced"
        );
        assert!(
            !html.contains("{{PROPERTY_UNIFORM_MAP}}"),
            "placeholder not replaced"
        );
        assert!(
            !html.contains("{{PROPERTY_VALUES_JSON}}"),
            "placeholder not replaced"
        );
        assert!(html.contains("var BUFFERS = [];"), "no buffers expected");
    }

    #[test]
    fn test_generate_harness_inlines_buffers() {
        use crate::wallpaper::manifest::ShaderBuffer;
        let dir = std::env::temp_dir().join("mural_harness_buffer_test");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("main.glsl"),
            "void main() { fragColor = texture(state, vec2(.5)); }",
        )
        .unwrap();
        std::fs::write(
            dir.join("state.glsl"),
            "void main() { fragColor = vec4(1.0); } // </script>",
        )
        .unwrap();

        let mut manifest = shader_manifest();
        manifest.buffers = vec![ShaderBuffer {
            name: "state".into(),
            entry: "state.glsl".into(),
            size: Some([16, 2]),
            scale: None,
            float: true,
            linear: false,
        }];
        let html = generate_harness(&manifest, &dir).unwrap();
        assert!(html.contains(r#""name":"state""#), "buffer not described");
        assert!(html.contains(r#""size":[16,2]"#), "buffer size missing");
        assert!(html.contains("fragColor = vec4(1.0);"), "buffer source not inlined");
        assert!(!html.contains("// </script>"), "script end tag not escaped");
        assert!(!html.contains("{{BUFFERS_JSON}}"), "placeholder not replaced");

        manifest.buffers[0].name = "2bad".into();
        assert!(generate_harness(&manifest, &dir).is_err(), "bad name accepted");
        manifest.buffers[0].name = "state".into();
        manifest.buffers.push(manifest.buffers[0].clone());
        assert!(generate_harness(&manifest, &dir).is_err(), "duplicate name accepted");
    }
}
