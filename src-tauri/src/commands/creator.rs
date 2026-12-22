//! Tauri commands for creating and managing local Mural native wallpapers.

use std::path::PathBuf;

use super::CommandResultExt;
use crate::wallpaper::manifest::{
    BlendMode, LayerDef, LayerTransform, LayerType, TextAlign, TextConfig, VideoFit, WallpaperType,
};
use crate::wallpaper::we::ConversionResult;
use crate::wallpaper::{MuralManifest, WallpaperKind};

// ── Directory helpers ──────────────────────────────────────────────────────

/// Root directory for user-created Mural wallpapers.
fn creator_dir() -> anyhow::Result<PathBuf> {
    let dir = dirs::data_local_dir()
        .ok_or_else(|| anyhow::anyhow!("Could not determine local data directory"))?
        .join("mural")
        .join("created");
    if !dir.exists() {
        std::fs::create_dir_all(&dir)?;
    }
    Ok(dir)
}

fn confine_creator_wallpaper_dir(
    creator: &std::path::Path,
    wallpaper_path: &str,
) -> Result<PathBuf, String> {
    let creator = creator
        .canonicalize()
        .map_cmd_err("Failed to resolve creator directory")?;
    let wallpaper = PathBuf::from(wallpaper_path)
        .canonicalize()
        .map_cmd_err("Failed to resolve wallpaper directory")?;
    if !wallpaper.starts_with(&creator) || !wallpaper.is_dir() {
        return Err("Refusing to access a path outside the creator directory".to_string());
    }
    Ok(wallpaper)
}

fn confined_creator_wallpaper_dir(wallpaper_path: &str) -> Result<PathBuf, String> {
    let creator = creator_dir().map_cmd_err("Failed to locate creator directory")?;
    confine_creator_wallpaper_dir(&creator, wallpaper_path)
}

// ── Response types ─────────────────────────────────────────────────────────

/// Summary of a locally-created Mural wallpaper.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone)]
pub struct CreatorWallpaper {
    /// Absolute path to the wallpaper directory.
    pub path: String,
    /// Parsed manifest.
    pub manifest: MuralManifest,
}

// ── Boilerplate generators ─────────────────────────────────────────────────

fn default_shader_src() -> &'static str {
    r"// Uniforms injected by Mural: iTime (float), iResolution (vec2), iMouse (vec2)
// Property uniforms are also injected based on mural.json properties.

void main() {
    vec2 uv = gl_FragCoord.xy / iResolution;
    vec3 col = 0.5 + 0.5 * cos(iTime + uv.xyx + vec3(0.0, 2.0, 4.0));
    gl_FragColor = vec4(col, 1.0);
}
"
}

fn default_web_src() -> &'static str {
    r"<!DOCTYPE html>
<html>
<head>
  <meta charset='utf-8'>
  <style>
    * { margin: 0; padding: 0; }
    body { overflow: hidden; background: #000; }
    canvas { display: block; width: 100vw; height: 100vh; }
  </style>
</head>
<body>
  <canvas id='c'></canvas>
  <script>
    const canvas = document.getElementById('c');
    const ctx = canvas.getContext('2d');
    function resize() { canvas.width = innerWidth; canvas.height = innerHeight; }
    window.addEventListener('resize', resize);
    resize();
    let t = 0;
    function draw() {
      t += 0.005;
      ctx.fillStyle = `hsl(${(t * 30) % 360}, 60%, 15%)`;
      ctx.fillRect(0, 0, canvas.width, canvas.height);
      requestAnimationFrame(draw);
    }
    draw();
  </script>
</body>
</html>
"
}

fn default_manifest_json(title: &str, wallpaper_type: &str, entry: &str) -> String {
    format!(
        r#"{{
  "version": "1",
  "type": "{wallpaper_type}",
  "title": "{title}",
  "description": "",
  "author": "",
  "tags": [],
  "entry": "{entry}",
  "audio": false,
  "properties": {{}}
}}
"#
    )
}

fn default_scene_manifest_json(title: &str) -> String {
    format!(
        r#"{{
  "version": "1",
  "type": "scene",
  "title": "{title}",
  "description": "",
  "author": "",
  "tags": [],
  "entry": "__scene_harness.html",
  "audio": false,
  "properties": {{}},
  "loop_video": true,
  "fit": "cover",
  "muted": false,
  "layers": [
    {{
      "id": "background",
      "name": "Background",
      "type": "shader",
      "src": "background.glsl",
      "visible": true,
      "opacity": 1.0,
      "blend_mode": "normal"
    }}
  ]
}}
"#
    )
}

// ── Commands ───────────────────────────────────────────────────────────────

/// Create a new wallpaper directory with boilerplate files.
///
/// `wallpaper_type` must be `"shader"` or `"web"`.
/// Returns the resulting `CreatorWallpaper` on success.
#[tauri::command]
pub async fn create_wallpaper(
    title: String,
    wallpaper_type: String,
) -> Result<CreatorWallpaper, String> {
    if title.trim().is_empty() {
        return Err("Title cannot be empty".to_string());
    }
    let wtype = wallpaper_type.to_lowercase();
    if wtype != "shader" && wtype != "web" && wtype != "video" && wtype != "scene" {
        return Err(format!(
            "Unsupported wallpaper type '{}'. Use 'shader', 'web', 'video', or 'scene'.",
            wallpaper_type
        ));
    }

    let dir = creator_dir().map_cmd_err("Failed to locate creator directory")?;

    // Sanitize title into a safe directory name.
    let safe_name: String = title
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let safe_name = safe_name.trim_matches('_').to_lowercase();
    if safe_name.is_empty() {
        return Err("Title produced an empty directory name".to_string());
    }

    // Append a counter suffix if the directory already exists.
    let mut wallpaper_dir = dir.join(&safe_name);
    let mut counter = 1u32;
    while wallpaper_dir.exists() {
        wallpaper_dir = dir.join(format!("{safe_name}-{counter}"));
        counter += 1;
    }

    std::fs::create_dir_all(&wallpaper_dir).map_cmd_err("Failed to create wallpaper directory")?;

    if wtype == "scene" {
        // Scene: create background.glsl + scene manifest with one default layer.
        std::fs::write(wallpaper_dir.join("background.glsl"), default_shader_src())
            .map_cmd_err("Failed to write background.glsl")?;
        std::fs::write(
            wallpaper_dir.join("mural.json"),
            default_scene_manifest_json(&title),
        )
        .map_cmd_err("Failed to write mural.json")?;

        let manifest =
            MuralManifest::load(&wallpaper_dir).map_cmd_err("Failed to read created manifest")?;
        return Ok(CreatorWallpaper {
            path: wallpaper_dir.to_string_lossy().into_owned(),
            manifest,
        });
    }

    let entry = if wtype == "shader" {
        std::fs::write(wallpaper_dir.join("main.glsl"), default_shader_src())
            .map_cmd_err("Failed to write entry file")?;
        "main.glsl"
    } else if wtype == "web" {
        std::fs::write(wallpaper_dir.join("index.html"), default_web_src())
            .map_cmd_err("Failed to write entry file")?;
        "index.html"
    } else {
        // video: the user copies their own .mp4 into the directory
        "video.mp4"
    };

    std::fs::write(
        wallpaper_dir.join("mural.json"),
        default_manifest_json(&title, &wtype, entry),
    )
    .map_cmd_err("Failed to write mural.json")?;

    let manifest =
        MuralManifest::load(&wallpaper_dir).map_cmd_err("Failed to read created manifest")?;
    Ok(CreatorWallpaper {
        path: wallpaper_dir.to_string_lossy().into_owned(),
        manifest,
    })
}

/// List all wallpapers in the creator directory.
#[tauri::command]
pub async fn list_creator_wallpapers() -> Result<Vec<CreatorWallpaper>, String> {
    let dir = creator_dir().map_cmd_err("Failed to locate creator directory")?;

    let mut result = Vec::new();
    let entries = std::fs::read_dir(&dir).map_cmd_err("Failed to read creator directory")?;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        if let Ok(manifest) = MuralManifest::load(&path) {
            result.push(CreatorWallpaper {
                path: path.to_string_lossy().into_owned(),
                manifest,
            });
        }
    }
    result.sort_by(|a, b| a.manifest.title.cmp(&b.manifest.title));
    Ok(result)
}

/// Get a single creator wallpaper by directory path.
#[tauri::command]
pub async fn get_creator_wallpaper(wallpaper_path: String) -> Result<CreatorWallpaper, String> {
    let path = PathBuf::from(&wallpaper_path);
    let manifest = MuralManifest::load(&path).map_cmd_err("Failed to load manifest")?;
    Ok(CreatorWallpaper {
        path: wallpaper_path,
        manifest,
    })
}

/// Read the text content of a file inside a wallpaper directory.
///
/// The `filename` must be a plain filename (no path separators) to prevent
/// directory traversal.
#[tauri::command]
pub async fn read_creator_file(wallpaper_path: String, filename: String) -> Result<String, String> {
    let safe = safe_filename(&filename)?;
    let file_path = confined_creator_wallpaper_dir(&wallpaper_path)?.join(safe);
    std::fs::read_to_string(&file_path).map_cmd_err("Failed to read file")
}

/// Write text content to a file inside a wallpaper directory.
///
/// The `filename` must be a plain filename (no path separators).
#[tauri::command]
pub async fn write_creator_file(
    wallpaper_path: String,
    filename: String,
    content: String,
) -> Result<(), String> {
    let safe = safe_filename(&filename)?;
    let file_path = confined_creator_wallpaper_dir(&wallpaper_path)?.join(safe);
    std::fs::write(&file_path, content).map_cmd_err("Failed to write file")
}

/// Persist an updated `mural.json` for a creator wallpaper.
#[tauri::command]
pub async fn save_creator_manifest(
    wallpaper_path: String,
    mut manifest: MuralManifest,
) -> Result<(), String> {
    let dir = PathBuf::from(&wallpaper_path);
    keep_saved_preview(&mut manifest, &dir);
    let json =
        serde_json::to_string_pretty(&manifest).map_cmd_err("Failed to serialise manifest")?;
    std::fs::write(dir.join("mural.json"), json).map_cmd_err("Failed to write mural.json")
}

/// Studio saves its in-memory manifest; keep a preview captured since it
/// was loaded instead of dropping it.
fn keep_saved_preview(manifest: &mut MuralManifest, dir: &std::path::Path) {
    if manifest.preview.is_some() {
        return;
    }
    if let Ok(on_disk) = MuralManifest::load(dir) {
        if let Some(p) = on_disk.preview.filter(|p| dir.join(p).is_file()) {
            manifest.preview = Some(p);
        }
    }
}

/// Save a frame captured from Studio's live preview (a PNG data URL) as the
/// project's `preview.png`, for projects that have no preview image.
/// Returns the preview's file name.
#[tauri::command]
pub async fn save_creator_preview(wallpaper_path: String, png_data_url: String) -> Result<String, String> {
    use base64::Engine;
    let dir = PathBuf::from(&wallpaper_path);
    let mut manifest = MuralManifest::load(&dir).map_cmd_err("Failed to load manifest")?;
    if let Some(p) = manifest.preview.as_ref().filter(|p| dir.join(p).is_file()) {
        return Ok(p.clone());
    }
    let b64 = png_data_url
        .strip_prefix("data:image/png;base64,")
        .ok_or("Expected a PNG data URL")?;
    let png = base64::engine::general_purpose::STANDARD
        .decode(b64)
        .map_cmd_err("Invalid preview data")?;
    // Reject blank captures (an unrendered WebGL canvas reads back as one colour).
    let img = image::load_from_memory_with_format(&png, image::ImageFormat::Png)
        .map_cmd_err("Invalid preview image")?
        .to_rgba8();
    if is_flat(&img) {
        return Err("Preview frame was blank".into());
    }
    std::fs::write(dir.join("preview.png"), &png).map_cmd_err("Failed to write preview.png")?;
    manifest.preview = Some("preview.png".to_string());
    manifest.save(&dir).map_cmd_err("Failed to update mural.json")?;
    Ok("preview.png".to_string())
}

fn is_flat(img: &image::RgbaImage) -> bool {
    let mut px = img.pixels();
    let Some(first) = px.next() else { return true };
    px.step_by(7).all(|p| {
        p.0.iter()
            .zip(first.0.iter())
            .all(|(a, b)| (*a as i16 - *b as i16).abs() <= 2)
    })
}

/// Delete a creator wallpaper directory entirely.
/// Copy `src` (a converted wallpaper or a project) into a new project of
/// its own under `creator`: titled "<title> (remix)", with no Workshop link,
/// so Studio lists it and a reconversion never replaces it.
pub fn remix_into(src: &std::path::Path, creator: &std::path::Path) -> anyhow::Result<PathBuf> {
    fn copy_dir(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
        std::fs::create_dir_all(to)?;
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            let dest = to.join(entry.file_name());
            if entry.file_type()?.is_dir() {
                copy_dir(&entry.path(), &dest)?;
            } else {
                std::fs::copy(entry.path(), dest)?;
            }
        }
        Ok(())
    }
    let mut manifest = MuralManifest::load(src)?;
    manifest.title = format!("{} (remix)", manifest.title);
    manifest.source = None;
    let base = src.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "wallpaper".into());
    let mut dest = creator.join(format!("{base}-remix"));
    let mut n = 2u32;
    while dest.exists() {
        dest = creator.join(format!("{base}-remix-{n}"));
        n += 1;
    }
    if let Err(e) = copy_dir(src, &dest) {
        let _ = std::fs::remove_dir_all(&dest);
        return Err(e.into());
    }
    crate::wallpaper::we::helpers::write_manifest(&dest, &manifest)?;
    Ok(dest)
}

/// Remix a Library wallpaper's native version as a new Studio project.
#[tauri::command]
pub async fn remix_wallpaper(wallpaper_path: String) -> Result<CreatorWallpaper, String> {
    let creator = creator_dir().map_cmd_err("Failed to locate creator directory")?;
    let src = PathBuf::from(&wallpaper_path);
    if !src.starts_with(&creator) {
        return Err("Only a wallpaper in Mural's own folder can be remixed".to_string());
    }
    let dest = tokio::task::spawn_blocking(move || remix_into(&src, &creator))
        .await
        .map_cmd_err("Remix task panicked")?
        .map_err(|e| format!("Remix failed: {e:#}"))?;
    let manifest = MuralManifest::load(&dest).map_cmd_err("Failed to read the remix")?;
    Ok(CreatorWallpaper { path: dest.to_string_lossy().into_owned(), manifest })
}

#[tauri::command]
pub async fn delete_creator_wallpaper(
    wallpaper_path: String,
    state: tauri::State<'_, crate::AppState>,
) -> Result<(), String> {
    // Safety: only allow deletion from within the creator directory.
    let creator = creator_dir().map_cmd_err("Failed to locate creator directory")?;
    let path = PathBuf::from(&wallpaper_path);
    if !path.starts_with(&creator) {
        return Err("Refusing to delete a path outside the creator directory".to_string());
    }
    if !path.is_dir() {
        return Err(format!("'{}' is not a directory", wallpaper_path));
    }
    std::fs::remove_dir_all(&path).map_cmd_err("Failed to delete wallpaper directory")?;
    if let Err(e) = state.db.forget_path(&wallpaper_path).await {
        log::warn!("Deleted {wallpaper_path} but could not drop its favourite/collections: {e}");
    }
    Ok(())
}

/// Return the wallpaper kind for a creator wallpaper.
#[tauri::command]
pub async fn get_creator_wallpaper_kind(wallpaper_path: String) -> Result<String, String> {
    let path = std::path::Path::new(&wallpaper_path);
    let kind = crate::wallpaper::detect_wallpaper_kind(path);
    let s = match kind {
        WallpaperKind::MuralWeb => "mural_web",
        WallpaperKind::MuralShader => "mural_shader",
        WallpaperKind::MuralVideo => "mural_video",
        WallpaperKind::MuralScene => "mural_scene",
        WallpaperKind::SteamWorkshop => "steam_workshop",
    };
    Ok(s.to_string())
}

/// Add a new layer to a Scene wallpaper's `layers` array.
///
/// - `id` must match `^[a-z0-9-]+$` and be unique within the scene.
/// - For `layer_type = "shader"`, a boilerplate GLSL file named `{id}.glsl`
///   is created automatically if no `src` is provided.
/// - Returns the updated `MuralManifest`.
#[tauri::command]
pub async fn add_scene_layer(
    wallpaper_path: String,
    id: String,
    name: String,
    layer_type: String,
    src: Option<String>,
) -> Result<MuralManifest, String> {
    validate_layer_id(&id)?;

    let path = PathBuf::from(&wallpaper_path);
    let mut manifest = MuralManifest::load(&path).map_cmd_err("Failed to load manifest")?;

    if manifest.layers.iter().any(|l| l.id == id) {
        return Err(format!("Layer id '{}' already exists in this scene", id));
    }

    let ltype = parse_layer_type(&layer_type)?;

    let resolved_src = match ltype {
        LayerType::Shader => {
            let filename = src.unwrap_or_else(|| format!("{}.glsl", id));
            let shader_path = path.join(&filename);
            if !shader_path.exists() {
                std::fs::write(&shader_path, default_shader_src())
                    .map_cmd_err("Failed to create shader file")?;
            }
            Some(filename)
        }
        LayerType::Video | LayerType::Image => src,
        LayerType::Color | LayerType::Text | LayerType::Backdrop => None,
        LayerType::Particle => {
            // Particle layers use a procedural GLSL shader as their src
            src.or_else(|| Some(format!("{}.glsl", id)))
        }
    };

    let default_text_config = if ltype == LayerType::Text {
        Some(TextConfig {
            content: "Hello World".to_string(),
            font_family: "sans-serif".to_string(),
            font_size: 48.0,
            color: "#ffffff".to_string(),
            align: TextAlign::Center,
            dynamic: false,
        })
    } else {
        None
    };

    let layer = LayerDef {
        texture_size: None,
        property_scripts: Default::default(),
        property_animations: Default::default(),
        opacity_animation: None,
        opacity_script: None,
        id,
        name,
        layer_type: ltype,
        src: resolved_src,
        visible: true,
        opacity: 1.0,
        blend_mode: BlendMode::Normal,
        properties: std::collections::HashMap::new(),
        loop_video: true,
        fit: VideoFit::Cover,
        muted: false,
        color: None,
        transform: LayerTransform::default(),
        parallax: 0.0,
        we_parallax: None,
        inputs: std::collections::HashMap::new(),
        mask_id: None,
        sprite_sheet: None,
        puppet: None,
        text_config: default_text_config,
        input_configs: std::collections::HashMap::new(),
        vertex_src: None,
        particle_config: None,
        passes: vec![],
    };

    manifest.layers.push(layer);
    save_manifest(&path, &manifest)?;
    Ok(manifest)
}

/// Remove a layer from a Scene wallpaper by its ID.
/// Returns the updated `MuralManifest`.
#[tauri::command]
pub async fn remove_scene_layer(
    wallpaper_path: String,
    layer_id: String,
) -> Result<MuralManifest, String> {
    let path = PathBuf::from(&wallpaper_path);
    let mut manifest = MuralManifest::load(&path).map_cmd_err("Failed to load manifest")?;

    let before = manifest.layers.len();
    manifest.layers.retain(|l| l.id != layer_id);
    if manifest.layers.len() == before {
        return Err(format!("Layer '{}' not found in this scene", layer_id));
    }

    save_manifest(&path, &manifest)?;
    Ok(manifest)
}

/// Reorder layers in a Scene wallpaper by providing the full ordered list of IDs.
///
/// All existing layer IDs must be present in `layer_ids`; no additions or
/// deletions are performed.  Returns the updated `MuralManifest`.
#[tauri::command]
pub async fn reorder_scene_layers(
    wallpaper_path: String,
    layer_ids: Vec<String>,
) -> Result<MuralManifest, String> {
    let path = PathBuf::from(&wallpaper_path);
    let mut manifest = MuralManifest::load(&path).map_cmd_err("Failed to load manifest")?;

    if layer_ids.len() != manifest.layers.len() {
        return Err(format!(
            "layer_ids length ({}) does not match current layer count ({})",
            layer_ids.len(),
            manifest.layers.len()
        ));
    }

    let mut reordered = Vec::with_capacity(manifest.layers.len());
    for id in &layer_ids {
        let layer = manifest
            .layers
            .iter()
            .find(|l| &l.id == id)
            .ok_or_else(|| format!("Layer '{}' not found in this scene", id))?
            .clone();
        reordered.push(layer);
    }

    manifest.layers = reordered;
    save_manifest(&path, &manifest)?;
    Ok(manifest)
}

/// Copy a file from anywhere on the filesystem into a wallpaper directory.
///
/// Returns the filename (basename) that was copied, suitable for use as `src`
/// or `entry` in a manifest.  If a file with the same name already exists in
/// the destination it is overwritten.
#[tauri::command]
pub async fn import_creator_file(
    wallpaper_path: String,
    source_path: String,
) -> Result<String, String> {
    let src = std::path::Path::new(&source_path);
    let filename = src
        .file_name()
        .ok_or_else(|| format!("Invalid source path: '{source_path}'"))?
        .to_string_lossy()
        .to_string();
    let dest = std::path::Path::new(&wallpaper_path).join(&filename);
    std::fs::copy(&source_path, &dest).map_err(|e| {
        format!(
            "Failed to copy '{}' → '{}': {e}",
            source_path,
            dest.display()
        )
    })?;
    Ok(filename)
}

/// The two ways a preview can be loaded in an iframe.
///
/// - `Srcdoc`: HTML content set directly on the iframe `srcdoc` attribute
///   (null-origin, no filesystem access — used for shader/scene/web).
/// - `Src`: an `https://asset.localhost/…` URL set as the iframe `src`
///   (preserves the document origin so relative paths and media streaming work
#[derive(serde::Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum PreviewContent {
    Srcdoc { content: String },
    Src { url: String },
}

/// Generate the preview for a Mural wallpaper.
///
/// Returns `None` if the wallpaper type has no embeddable preview.
#[tauri::command]
pub async fn generate_preview_html(
    wallpaper_path: String,
) -> Result<Option<PreviewContent>, String> {
    let dir = PathBuf::from(&wallpaper_path);
    let manifest = MuralManifest::load(&dir).map_cmd_err("Failed to load manifest")?;

    match manifest.wallpaper_type {
        WallpaperType::Scene => {
            let content =
                crate::wallpaper::scene_harness::generate_preview_harness(&manifest, &dir)
                    .map_err(|e| e.to_string())?;
            Ok(Some(PreviewContent::Srcdoc { content }))
        }
        WallpaperType::Shader => {
            let content = crate::wallpaper::shader_harness::generate_harness(&manifest, &dir)
                .map_err(|e| e.to_string())?;
            Ok(Some(PreviewContent::Srcdoc { content }))
        }
        WallpaperType::Web => {
            let entry_path = dir.join(&manifest.entry);
            if !entry_path.exists() {
                return Ok(None);
            }
            let port = crate::PREVIEW_SERVER_PORT.get().copied().unwrap_or(0);
            if port == 0 {
                return Ok(None);
            }
            // Serve via the local HTTP preview server so relative resources
            // (scripts, stylesheets, images) resolve correctly.  The /serve/
            // route preserves the path structure so the browser resolves
            // siblings (e.g. p5.js) relative to the index.html URL.
            //
            // Append manifest properties as query params so the injected
            // Mural bridge can forward them to wallpaperPropertyListener.
            let query = build_web_params_query(&manifest.properties);
            let url = format!(
                "http://127.0.0.1:{port}/serve{}{}",
                entry_path.to_string_lossy(),
                query,
            );
            Ok(Some(PreviewContent::Src { url }))
        }
        WallpaperType::Video => {
            let video_path = dir.join(&manifest.entry);
            if !video_path.exists() {
                return Ok(None);
            }
            let port = crate::PREVIEW_SERVER_PORT.get().copied().unwrap_or(0);
            if port == 0 {
                return Ok(None);
            }
            // webkit2gtk decodes video via GStreamer. H.264 in MP4 requires
            // gst-libav which is often absent. VP8/VP9 in WebM works natively
            // with gst-plugins-good (usually installed). Transcode non-WebM
            // files with ffmpeg and cache the result.
            let ext = video_path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let serve_path = if ext == "webm" {
                video_path.clone()
            } else {
                match transcode_for_preview(&video_path).await {
                    Some(p) => p,
                    None => return Ok(None),
                }
            };
            let encoded = urlencoding::encode(serve_path.to_string_lossy().as_ref()).into_owned();
            let url = format!("http://127.0.0.1:{port}/file?path={encoded}");
            Ok(Some(PreviewContent::Src { url }))
        }
    }
}

/// Convert a downloaded Wallpaper Engine workshop directory into a Mural native
/// wallpaper in the creator directory.
///
/// `wallpaper_path` must be the absolute path to a directory containing a
/// `project.json` (as downloaded by SteamCMD / Steam).
///
/// Returns a `ConversionResult` with the new wallpaper path and any non-fatal
/// warnings (skipped assets, unsupported features, etc.).
#[tauri::command]
pub async fn convert_workshop_wallpaper(
    wallpaper_path: String,
) -> Result<ConversionResult, String> {
    let we_dir = std::path::Path::new(&wallpaper_path);

    if !we_dir.join("project.json").exists() {
        return Err(format!(
            "No project.json found in '{}' — not a valid Wallpaper Engine directory",
            wallpaper_path
        ));
    }

    // Run in a blocking thread because conversion involves heavy file I/O
    tokio::task::spawn_blocking({
        let we_dir = we_dir.to_path_buf();
        move || crate::wallpaper::we::convert_wallpaper(&we_dir)
    })
    .await
    .map_cmd_err("Task panicked during wallpaper conversion")?
    .map(|mut result| {
        // Converter diagnostics drown out what the wallpaper actually loses.
        let (notes, losses): (Vec<_>, Vec<_>) = result
            .warnings
            .drain(..)
            .partition(|w| crate::wallpaper::we::is_conversion_note(w));
        for note in &notes {
            log::debug!("WE conversion: {note}");
        }
        result.warnings = losses;
        result
    })
    .map_err(|e| format!("Conversion failed: {e}"))
}

// ── Private helpers ────────────────────────────────────────────────────────

/// Transcode a video to VP8 WebM so webkit2gtk can play it without gst-libav.
///
/// Uses ffmpeg (required on any system running video wallpapers). The output
/// is cached in /tmp so subsequent opens are instant. Limits to the first
/// 30 s at 480p — sufficient for a looping wallpaper preview.
///
/// Cache key suffix `v2` busts any files made with the old `-quality realtime`
/// settings, which produced non-seekable streams that caused demux errors.
async fn transcode_for_preview(video_path: &std::path::Path) -> Option<std::path::PathBuf> {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};

    let mut h = DefaultHasher::new();
    video_path.hash(&mut h);
    let out = std::env::temp_dir().join(format!("mural_pv2_{:016x}.webm", h.finish()));
    if out.exists() {
        return Some(out);
    }

    log::info!("Transcoding video preview: {}", video_path.display());
    let ok = tokio::process::Command::new("ffmpeg")
        .args([
            "-i",
            video_path.to_str()?,
            "-t",
            "30", // cap at 30 s — enough for looped wallpaper
            "-vf",
            "scale=-2:480", // 480p, fast to encode
            "-c:v",
            "libvpx",
            "-b:v",
            "1M",
            "-g",
            "48",  // keyframe every 2 s at 24 fps — needed for seeking
            "-an", // no audio (preview is muted)
            "-y",
            out.to_str()?,
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .await
        .map(|s| s.success())
        .unwrap_or(false);

    if ok && out.exists() {
        Some(out)
    } else {
        None
    }
}

/// Build a URL query string from manifest properties for web wallpaper previews.
/// Each property's current default value is encoded so the Mural bridge can
/// pass it to `wallpaperPropertyListener.applyUserProperties`.
fn build_web_params_query(
    props: &std::collections::HashMap<String, crate::wallpaper::manifest::PropertyDef>,
) -> String {
    use crate::wallpaper::manifest::PropertyDef;
    if props.is_empty() {
        return String::new();
    }
    let pairs: Vec<String> = props
        .iter()
        .filter_map(|(k, def)| {
            let v = match def {
                PropertyDef::Slider { default, .. } => format!("{default}"),
                PropertyDef::Toggle { default, .. } => format!("{default}"),
                PropertyDef::Color { default, .. } => urlencoding::encode(default).into_owned(),
                PropertyDef::Select { default, .. } => urlencoding::encode(default).into_owned(),
                PropertyDef::Text { .. } | PropertyDef::Vector { .. } => return None, // not user controls
            };
            Some(format!("{}={v}", urlencoding::encode(k)))
        })
        .collect();
    if pairs.is_empty() {
        return String::new();
    }
    format!("?{}", pairs.join("&"))
}

fn save_manifest(path: &PathBuf, manifest: &MuralManifest) -> Result<(), String> {
    let json =
        serde_json::to_string_pretty(manifest).map_cmd_err("Failed to serialise manifest")?;
    std::fs::write(path.join("mural.json"), json).map_cmd_err("Failed to write mural.json")
}

fn validate_layer_id(id: &str) -> Result<(), String> {
    if id.is_empty() {
        return Err("Layer id cannot be empty".to_string());
    }
    if !id
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return Err(format!(
            "Layer id '{}' is invalid — only lowercase letters, digits, and hyphens are allowed",
            id
        ));
    }
    Ok(())
}

fn parse_layer_type(s: &str) -> Result<LayerType, String> {
    match s {
        "shader"   => Ok(LayerType::Shader),
        "video"    => Ok(LayerType::Video),
        "image"    => Ok(LayerType::Image),
        "color"    => Ok(LayerType::Color),
        "text"     => Ok(LayerType::Text),
        "particle" => Ok(LayerType::Particle),
        other => Err(format!(
            "Unknown layer type '{}'. Use 'shader', 'video', 'image', 'color', 'text', or 'particle'.",
            other
        )),
    }
}

// ── Helpers ────────────────────────────────────────────────────────────────

/// Validate that `filename` contains no path separators or dangerous characters.
fn safe_filename(filename: &str) -> Result<&str, String> {
    if filename.contains('/') || filename.contains('\\') || filename.contains("..") {
        return Err(format!("Invalid filename: '{}'", filename));
    }
    if filename.is_empty() {
        return Err("Filename cannot be empty".to_string());
    }
    Ok(filename)
}

// ── Tests ──────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flat_frames_are_rejected_and_rendered_ones_kept() {
        let blank = image::RgbaImage::from_pixel(32, 16, image::Rgba([0, 0, 0, 255]));
        assert!(is_flat(&blank));
        let mut drawn = blank.clone();
        for x in 0..32 {
            drawn.put_pixel(x, 8, image::Rgba([200, 90, 40, 255]));
        }
        assert!(!is_flat(&drawn));
    }

    #[test]
    fn studio_save_keeps_a_captured_preview() {
        let dir = std::env::temp_dir().join(format!("mural-keep-preview-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("preview.png"), b"png").unwrap();
        std::fs::write(
            dir.join("mural.json"),
            r#"{"version":"1","type":"shader","title":"T","entry":"a.glsl","preview":"preview.png"}"#,
        )
        .unwrap();
        let mut stale: MuralManifest = serde_json::from_str(
            r#"{"version":"1","type":"shader","title":"T","entry":"a.glsl"}"#,
        )
        .unwrap();
        keep_saved_preview(&mut stale, &dir);
        assert_eq!(stale.preview.as_deref(), Some("preview.png"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn test_confine_creator_wallpaper_dir_rejects_outside_path() {
        let root = std::env::temp_dir().join(format!("mural-creator-test-{}", std::process::id()));
        let creator = root.join("created");
        let wallpaper = creator.join("wallpaper");
        let outside = root.join("outside");
        std::fs::create_dir_all(&wallpaper).unwrap();
        std::fs::create_dir_all(&outside).unwrap();

        assert_eq!(
            confine_creator_wallpaper_dir(&creator, &wallpaper.to_string_lossy()).unwrap(),
            wallpaper.canonicalize().unwrap()
        );
        assert!(confine_creator_wallpaper_dir(&creator, &outside.to_string_lossy()).is_err());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn test_safe_filename_valid() {
        assert_eq!(safe_filename("main.glsl"), Ok("main.glsl"));
        assert_eq!(safe_filename("index.html"), Ok("index.html"));
    }

    #[test]
    fn test_safe_filename_traversal() {
        assert!(safe_filename("../secret").is_err());
        assert!(safe_filename("sub/file.txt").is_err());
        assert!(safe_filename("").is_err());
    }

    #[test]
    fn test_default_manifest_json_valid() {
        let json = default_manifest_json("My Wallpaper", "shader", "main.glsl");
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["title"], "My Wallpaper");
        assert_eq!(v["type"], "shader");
        assert_eq!(v["entry"], "main.glsl");
        assert_eq!(v["version"], "1");
    }

    #[test]
    fn test_default_shader_src_valid_glsl_fragment() {
        let src = default_shader_src();
        assert!(src.contains("void main()"));
        assert!(src.contains("gl_FragColor"));
        assert!(src.contains("iResolution"));
    }

    #[test]
    fn test_default_web_src_valid_html() {
        let src = default_web_src();
        assert!(src.contains("<!DOCTYPE html>"));
        assert!(src.contains("<canvas"));
        assert!(src.contains("requestAnimationFrame"));
    }

    #[test]
    fn test_default_scene_manifest_json_valid() {
        let json = default_scene_manifest_json("Neon City");
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["type"], "scene");
        assert_eq!(v["title"], "Neon City");
        assert_eq!(v["entry"], "__scene_harness.html");
        assert!(v["layers"].is_array());
        assert_eq!(v["layers"][0]["id"], "background");
        assert_eq!(v["layers"][0]["type"], "shader");
        assert_eq!(v["layers"][0]["src"], "background.glsl");
    }

    #[test]
    fn test_validate_layer_id() {
        assert!(validate_layer_id("bg").is_ok());
        assert!(validate_layer_id("rain-shader").is_ok());
        assert!(validate_layer_id("layer01").is_ok());
        assert!(validate_layer_id("").is_err());
        assert!(validate_layer_id("My Layer").is_err()); // spaces not allowed
        assert!(validate_layer_id("BIG").is_err()); // uppercase not allowed
        assert!(validate_layer_id("a_b").is_err()); // underscores not allowed
    }

    #[test]
    fn test_parse_layer_type() {
        assert!(matches!(parse_layer_type("shader"), Ok(LayerType::Shader)));
        assert!(matches!(parse_layer_type("video"), Ok(LayerType::Video)));
        assert!(matches!(parse_layer_type("image"), Ok(LayerType::Image)));
        assert!(matches!(parse_layer_type("color"), Ok(LayerType::Color)));
        assert!(matches!(parse_layer_type("text"), Ok(LayerType::Text)));
        assert!(parse_layer_type("unknown").is_err());
    }
}

#[cfg(test)]
mod remix_tests {
    use super::*;

    #[test]
    fn remix_copies_into_an_unlinked_project_with_its_own_name() {
        let creator = std::env::temp_dir().join(format!("mural-remix-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&creator);
        let src = creator.join("cybering");
        std::fs::create_dir_all(src.join("assets")).unwrap();
        std::fs::write(src.join("assets/a.png"), b"png").unwrap();
        std::fs::write(
            src.join("mural.json"),
            r#"{"version":"1","type":"web","title":"Cybering","entry":"index.html",
               "source":{"kind":"steam_workshop","workshop_id":"2326102392","original_path":"/w","converted_at":"t","converter":"0"}}"#,
        )
        .unwrap();

        let a = remix_into(&src, &creator).unwrap();
        let b = remix_into(&src, &creator).unwrap();
        assert_eq!(a.file_name().unwrap(), "cybering-remix");
        assert_eq!(b.file_name().unwrap(), "cybering-remix-2");
        let m = MuralManifest::load(&a).unwrap();
        assert_eq!(m.title, "Cybering (remix)");
        assert!(m.source.is_none());
        assert_eq!(std::fs::read(a.join("assets/a.png")).unwrap(), b"png");
        // The original keeps its link.
        assert!(MuralManifest::load(&src).unwrap().source.is_some());
        let _ = std::fs::remove_dir_all(&creator);
    }
}
