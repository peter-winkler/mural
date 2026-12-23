//! Scene harness generator for Mural Scene wallpapers.
//!
//! Generates a self-contained WebGL HTML file that composites multiple layers
//! using a ping-pong FBO pipeline. Supported layer types:
//! - **shader**: user-authored GLSL fragment shader
//! - **video**: HTML5 `<video>` element uploaded to a WebGL texture each frame
//! - **image**: `<img>` element uploaded to a WebGL texture once on load
//! - **color**: solid colour rendered via a simple fragment shader
//!
//! Blend modes (Normal/Add/Multiply/Screen/Overlay) and per-layer opacity are
//! applied during the composite pass.
//!
//! Writes two files to the wallpaper directory:
//! - `__scene_harness.html` — generated WebGL harness
//! - `project.json`         — lwe-compatible manifest for fallback playback

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

use super::manifest::{BlendMode, LayerType, MuralManifest, PropertyDef, ShaderPass, VideoFit};

const SCENE_HARNESS_TEMPLATE: &str = include_str!("scene_harness.html");

// ── Public API ────────────────────────────────────────────────────────────────

/// Generate the multi-layer scene harness HTML.
///
/// Processes all layers in `manifest.layers` regardless of type. If the layer
/// list is empty, the harness renders solid black.
pub fn generate_scene_harness(manifest: &MuralManifest, wallpaper_dir: &Path) -> Result<String> {
    let media_elements = build_media_elements(manifest, wallpaper_dir);
    let layer_config = build_layer_config_json(manifest)?;
    let shader_sources = build_shader_sources_json(manifest, wallpaper_dir)?;
    let prop_meta = build_property_uniform_map(manifest);
    let prop_vals = build_property_values_json(manifest);

    let vertex_sources = build_vertex_sources_json(manifest, wallpaper_dir);
    let puppets = build_puppets_json(manifest, wallpaper_dir);

    let html = SCENE_HARNESS_TEMPLATE
        .replace("{{MEDIA_ELEMENTS}}", &media_elements)
        .replace("{{LAYER_CONFIG_JSON}}", &layer_config)
        .replace("{{SHADER_SOURCES_JSON}}", &shader_sources)
        .replace("{{PROPERTY_UNIFORM_MAP}}", &prop_meta)
        .replace("{{PROPERTY_VALUES_JSON}}", &prop_vals)
        .replace("{{VERTEX_SOURCES_JSON}}", &vertex_sources)
        .replace("{{PUPPETS_JSON}}", &puppets)
        .replace(
            "{{SCRIPT_LAYERS_JSON}}",
            &serde_json::to_string(&manifest.script_layers).unwrap_or_else(|_| "[]".into()),
        )
        .replace(
            "{{USER_PROPERTIES_JSON}}",
            &serde_json::to_string(&manifest.user_properties).unwrap_or_else(|_| "{}".into()),
        )
        .replace("{{SCENE_SIZE_JSON}}", &scene_size_json(manifest))
        .replace("{{LEGACY_BLOOM_JSON}}", &legacy_bloom_json(manifest))
        .replace("{{CAMERA_SHAKE_JSON}}", &camera_shake_json(manifest))
        .replace("{{CAMERA_ZOOM_JSON}}", &camera_zoom_json(manifest))
        .replace("{{CAMERA_PATH_JSON}}", &camera_path_json(manifest))
        .replace("{{SCENE_HDR}}", if manifest.hdr { "true" } else { "false" })
        .replace("{{SHOW_ERRORS}}", "false");

    Ok(html)
}

/// Prepare a Scene wallpaper directory for playback.
///
/// Writes `__scene_harness.html` and `project.json`. Returns the wallpaper
/// directory path.
pub fn prepare_scene_wallpaper(manifest: &MuralManifest, wallpaper_dir: &Path) -> Result<PathBuf> {
    let html = generate_scene_harness(manifest, wallpaper_dir)?;

    std::fs::write(wallpaper_dir.join("__scene_harness.html"), &html)
        .context("Failed to write __scene_harness.html")?;

    let project_json = lwe_project_json(&manifest.title, "__scene_harness.html");
    std::fs::write(wallpaper_dir.join("project.json"), &project_json)
        .context("Failed to write project.json for scene wallpaper")?;

    log::debug!("Scene harness written to '{}'", wallpaper_dir.display());
    Ok(wallpaper_dir.to_path_buf())
}

/// Generate the scene harness HTML with images inlined as base64 data URIs.
///
/// Use this for embedded preview (`srcdoc` iframe) — no network requests needed.
/// Video layers still reference the absolute path (too large to inline).
fn scene_size_json(manifest: &MuralManifest) -> String {
    manifest
        .scene_size
        .map(|[w, h]| format!("[{w}, {h}]"))
        .unwrap_or_else(|| "null".into())
}

fn legacy_bloom_json(manifest: &MuralManifest) -> String {
    manifest
        .legacy_bloom
        .as_ref()
        .map(|bloom| serde_json::to_string(bloom).expect("LegacyBloom is serializable"))
        .unwrap_or_else(|| "null".into())
}

fn camera_zoom_json(manifest: &MuralManifest) -> String {
    manifest
        .camera_zoom
        .as_ref()
        .map(|zoom| serde_json::to_string(zoom).expect("CameraZoom is serializable"))
        .unwrap_or_else(|| "null".into())
}

fn camera_path_json(manifest: &MuralManifest) -> String {
    manifest
        .camera_path
        .as_ref()
        .map(|path| serde_json::to_string(path).expect("CameraPath is serializable"))
        .unwrap_or_else(|| "null".into())
}

fn camera_shake_json(manifest: &MuralManifest) -> String {
    manifest
        .camera_shake
        .as_ref()
        .map(|shake| serde_json::to_string(shake).expect("CameraShake is serializable"))
        .unwrap_or_else(|| "null".into())
}

pub fn generate_preview_harness(manifest: &MuralManifest, wallpaper_dir: &Path) -> Result<String> {
    let media_elements = build_media_elements_inline(manifest, wallpaper_dir);
    let layer_config = build_layer_config_json(manifest)?;
    let shader_sources = build_shader_sources_json(manifest, wallpaper_dir)?;
    let prop_meta = build_property_uniform_map(manifest);
    let prop_vals = build_property_values_json(manifest);
    let vertex_sources = build_vertex_sources_json(manifest, wallpaper_dir);
    let puppets = build_puppets_json(manifest, wallpaper_dir);

    let html = SCENE_HARNESS_TEMPLATE
        .replace("{{MEDIA_ELEMENTS}}", &media_elements)
        .replace("{{LAYER_CONFIG_JSON}}", &layer_config)
        .replace("{{SHADER_SOURCES_JSON}}", &shader_sources)
        .replace("{{PROPERTY_UNIFORM_MAP}}", &prop_meta)
        .replace("{{PROPERTY_VALUES_JSON}}", &prop_vals)
        .replace("{{VERTEX_SOURCES_JSON}}", &vertex_sources)
        .replace("{{PUPPETS_JSON}}", &puppets)
        .replace(
            "{{SCRIPT_LAYERS_JSON}}",
            &serde_json::to_string(&manifest.script_layers).unwrap_or_else(|_| "[]".into()),
        )
        .replace(
            "{{USER_PROPERTIES_JSON}}",
            &serde_json::to_string(&manifest.user_properties).unwrap_or_else(|_| "{}".into()),
        )
        .replace("{{SCENE_SIZE_JSON}}", &scene_size_json(manifest))
        .replace("{{LEGACY_BLOOM_JSON}}", &legacy_bloom_json(manifest))
        .replace("{{CAMERA_SHAKE_JSON}}", &camera_shake_json(manifest))
        .replace("{{CAMERA_ZOOM_JSON}}", &camera_zoom_json(manifest))
        .replace("{{CAMERA_PATH_JSON}}", &camera_path_json(manifest))
        .replace("{{SCENE_HDR}}", if manifest.hdr { "true" } else { "false" })
        .replace("{{SHOW_ERRORS}}", "true");

    Ok(html)
}

// ── HTML element builders ─────────────────────────────────────────────────────

/// Build HTML `<video>` and `<img>` elements for media layers.
///
/// Paths remain relative to the harness so they work in Tauri's asset:// iframe
/// and the confined mural-wp:// wallpaper scheme.
/// On-screen but invisible: WebKit does not autoplay a `display:none` video,
/// so it never decodes a frame for the texture upload (3650942631 drew black).
const VIDEO_STYLE: &str =
    "position:fixed;left:0;top:0;width:2px;height:2px;opacity:0.01;z-index:-1;pointer-events:none";

fn build_media_elements(manifest: &MuralManifest, wallpaper_dir: &Path) -> String {
    let mut out = String::new();
    for layer in &manifest.layers {
        match layer.layer_type {
            LayerType::Video => {
                let rel = layer.src.as_deref().unwrap_or("video.mp4");
                let src = rel.to_string();
                let loop_attr = if layer.loop_video { "loop" } else { "" };
                let muted_attr = if layer.muted { "muted" } else { "" };
                out.push_str(&format!(
                    "<video id=\"mural-vid-{id}\" src=\"{src}\" autoplay playsinline \
                     {loop_attr} {muted_attr} style=\"{VIDEO_STYLE}\"></video>\n",
                    id = layer.id,
                    src = src,
                    loop_attr = loop_attr,
                    muted_attr = muted_attr,
                    VIDEO_STYLE = VIDEO_STYLE,
                ));
            }
            LayerType::Image => {
                let rel = layer.src.as_deref().unwrap_or("image.png");
                let src = rel.to_string();
                out.push_str(&format!(
                    "<img id=\"mural-img-{id}\" src=\"{src}\" style=\"display:none\" \
                     onerror=\"console.error('mural: failed to load image [{id}]:', this.src)\">\n",
                    id = layer.id,
                    src = src,
                ));
            }
            _ => {}
        }
        // Channel static textures (iChannel1-3 for shader effect auxiliary files).
        for (ch, val) in &layer.inputs {
            if val.contains('.') {
                let src = val.to_string();
                out.push_str(&format!(
                    "<img id=\"mural-chan-{id}-{ch}\" src=\"{src}\" style=\"display:none\" \
                     onerror=\"console.error('mural: failed to load channel tex [{id}-ch{ch}]:', this.src)\">\n",
                    id = layer.id, ch = ch, src = src,
                ));
            }
        }

        // Particle sprite texture (JS particle engine loads it as a WebGL texture).
        if layer.layer_type == LayerType::Particle {
            if let Some(ref cfg) = layer.particle_config {
                if let Some(ref sprite) = cfg.sprite {
                    let src = sprite.to_string();
                    out.push_str(&format!(
                        "<img id=\"mural-sprite-{id}\" src=\"{src}\" style=\"display:none\" \
                         onerror=\"console.error('mural: failed to load particle sprite [{id}]:', this.src)\">\n",
                        id = layer.id, src = src,
                    ));
                }
            }
        }
    }
    out
}

/// Like `build_media_elements` but inlines images as base64 data URIs.
///
/// This makes the generated HTML self-contained for `srcdoc` iframe usage
/// where the null-origin context cannot load local filesystem paths.
fn build_media_elements_inline(manifest: &MuralManifest, wallpaper_dir: &Path) -> String {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    let mut out = String::new();
    for layer in &manifest.layers {
        match layer.layer_type {
            LayerType::Video => {
                // Video files are too large to inline; use absolute path.
                let rel = layer.src.as_deref().unwrap_or("video.mp4");
                let src = rel.to_string();
                let loop_attr = if layer.loop_video { "loop" } else { "" };
                let muted_attr = if layer.muted { "muted" } else { "" };
                out.push_str(&format!(
                    "<video id=\"mural-vid-{id}\" src=\"{src}\" autoplay playsinline \
                     {loop_attr} {muted_attr} style=\"{VIDEO_STYLE}\"></video>\n",
                    id = layer.id,
                    src = src,
                    loop_attr = loop_attr,
                    muted_attr = muted_attr,
                    VIDEO_STYLE = VIDEO_STYLE,
                ));
            }
            LayerType::Image => {
                let rel = layer.src.as_deref().unwrap_or("image.png");
                let abs_path = wallpaper_dir.join(rel);
                let src = if let Ok(bytes) = std::fs::read(&abs_path) {
                    let mime =
                        image_mime(abs_path.extension().and_then(|e| e.to_str()).unwrap_or(""));
                    format!("data:{mime};base64,{}", STANDARD.encode(&bytes))
                } else {
                    abs_path.to_string_lossy().into_owned()
                };
                out.push_str(&format!(
                    "<img id=\"mural-img-{id}\" src=\"{src}\" style=\"display:none\" \
                     onerror=\"console.error('mural: failed to load image [{id}]')\">\n",
                    id = layer.id,
                    src = src,
                ));
            }
            _ => {}
        }
        // Channel static textures (iChannel1-3 for shader effect auxiliary files).
        for (ch, val) in &layer.inputs {
            if val.contains('.') {
                let abs_path = wallpaper_dir.join(val);
                let src = if let Ok(bytes) = std::fs::read(&abs_path) {
                    let mime =
                        image_mime(abs_path.extension().and_then(|e| e.to_str()).unwrap_or(""));
                    format!("data:{mime};base64,{}", STANDARD.encode(&bytes))
                } else {
                    abs_path.to_string_lossy().into_owned()
                };
                out.push_str(&format!(
                    "<img id=\"mural-chan-{id}-{ch}\" src=\"{src}\" style=\"display:none\" \
                     onerror=\"console.error('mural: failed to load channel tex [{id}-ch{ch}]')\">\n",
                    id = layer.id, ch = ch, src = src,
                ));
            }
        }

        // Particle sprite texture (inlined as base64 for preview).
        if layer.layer_type == LayerType::Particle {
            if let Some(ref cfg) = layer.particle_config {
                if let Some(ref sprite) = cfg.sprite {
                    let abs_path = wallpaper_dir.join(sprite);
                    let src = if let Ok(bytes) = std::fs::read(&abs_path) {
                        let mime =
                            image_mime(abs_path.extension().and_then(|e| e.to_str()).unwrap_or(""));
                        format!("data:{mime};base64,{}", STANDARD.encode(&bytes))
                    } else {
                        abs_path.to_string_lossy().into_owned()
                    };
                    out.push_str(&format!(
                        "<img id=\"mural-sprite-{id}\" src=\"{src}\" style=\"display:none\" \
                         onerror=\"console.error('mural: failed to load particle sprite [{id}]')\">\n",
                        id = layer.id, src = src,
                    ));
                }
            }
        }
    }
    out
}

fn image_mime(ext: &str) -> &'static str {
    match ext.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        _ => "image/png",
    }
}

// ── JSON builders ─────────────────────────────────────────────────────────────

/// Build the LAYERS JSON array for the harness.
///
/// Each entry has: id, type, visible, opacity, blend (int), transform, parallax,
/// and optionally: elId (video/image), color ([r,g,b]), fitMode (int, video/image),
/// inputs ({ch: layerId} for shader iChannel bindings), maskId (string).
///
/// Blend int mapping: 0=normal 1=add 2=multiply 3=screen 4=overlay
///                    5=soft_light 6=hard_light 7=difference 8=exclusion
///                    9=color_dodge 10=color_burn 11=lighten 12=darken
///                    13=subtract 14=vivid_light 15=linear_light 16=pin_light
///                    17=hue 18=saturation 19=color 20=luminosity
/// Fit int mapping:   0=cover 1=contain 2=stretch
fn build_layer_config_json(manifest: &MuralManifest) -> Result<String> {
    let mut entries: Vec<serde_json::Value> = Vec::new();

    for layer in &manifest.layers {
        let blend = blend_mode_to_int(&layer.blend_mode);
        let t = &layer.transform;
        let mut entry = serde_json::json!({
            "id":      layer.id,
            "type":    layer_type_str(&layer.layer_type),
            "visible": layer.visible,
            "opacity": layer.opacity,
            "blend":   blend,
            "transform": {
                "origin":   t.origin,
                "scale":    t.scale,
                "rotation": t.rotation,
                "anchor":   t.anchor,
            },
            "parallax": layer.parallax,
        });
        if let Some(p) = &layer.we_parallax {
            entry["weParallax"] = serde_json::json!({
                "enabled": p.enabled,
                "amount": p.amount,
                "influence": p.influence,
                "delay": p.delay,
                "depth": p.depth,
            });
        }
        if let Some(a) = &layer.opacity_animation {
            entry["opacityAnim"] = serde_json::to_value(a)?;
        }
        if let Some(src) = &layer.opacity_script {
            entry["opacityScript"] = serde_json::json!(src);
        }

        // iChannel inputs: split into FBO layer-ID refs and static file refs.
        // Layer IDs never contain dots; filenames always do (e.g. ".png").
        if !layer.inputs.is_empty() {
            let mut fbo_obj: serde_json::Map<String, serde_json::Value> = serde_json::Map::new();
            let mut src_obj: serde_json::Map<String, serde_json::Value> = serde_json::Map::new();
            for (ch, val) in &layer.inputs {
                if val.contains('.') {
                    src_obj.insert(ch.to_string(), serde_json::json!(val));
                } else {
                    fbo_obj.insert(ch.to_string(), serde_json::json!(val));
                }
            }
            if !fbo_obj.is_empty() {
                entry["inputs"] = serde_json::Value::Object(fbo_obj);
            }
            // channelSrcs: static texture files loaded as WebGL textures (not FBOs).
            if !src_obj.is_empty() {
                entry["channelSrcs"] = serde_json::Value::Object(src_obj);
            }
        }

        if let Some(size) = layer.texture_size {
            entry["textureSize"] = serde_json::json!(size);
        }

        // Alpha mask (any layer type)
        if let Some(ref mask_id) = layer.mask_id {
            entry["maskId"] = serde_json::json!(mask_id);
        }

        // Per-channel texture wrap/filter config (shader layers with iChannel inputs)
        if !layer.input_configs.is_empty() {
            let mut cfg_obj: serde_json::Map<String, serde_json::Value> = serde_json::Map::new();
            for (ch, cfg) in &layer.input_configs {
                let wrap_str = match cfg.wrap {
                    super::manifest::TextureWrap::Repeat => "repeat",
                    super::manifest::TextureWrap::ClampToEdge => "clamp_to_edge",
                    super::manifest::TextureWrap::MirroredRepeat => "mirrored_repeat",
                };
                let filter_str = match cfg.filter {
                    super::manifest::TextureFilter::Linear => "linear",
                    super::manifest::TextureFilter::Nearest => "nearest",
                };
                cfg_obj.insert(
                    ch.to_string(),
                    serde_json::json!({
                        "wrap":   wrap_str,
                        "filter": filter_str,
                    }),
                );
            }
            entry["inputConfigs"] = serde_json::Value::Object(cfg_obj);
        }

        match layer.layer_type {
            LayerType::Video => {
                entry["elId"] = serde_json::json!(format!("mural-vid-{}", layer.id));
                entry["fitMode"] = serde_json::json!(fit_mode_to_int(&layer.fit));
            }
            LayerType::Image => {
                entry["elId"] = serde_json::json!(format!("mural-img-{}", layer.id));
                entry["fitMode"] = serde_json::json!(fit_mode_to_int(&layer.fit));
                if let Some(ref hex) = layer.color {
                    let [r, g, b] = hex_to_rgb_f32(hex);
                    entry["tint"] = serde_json::json!([r, g, b]);
                }
                if let Some(ref ss) = layer.sprite_sheet {
                    let frame_count = if ss.frame_count == 0 {
                        ss.cols * ss.rows
                    } else {
                        ss.frame_count
                    };
                    entry["spriteSheet"] = serde_json::json!({
                        "cols":       ss.cols,
                        "rows":       ss.rows,
                        "fps":        ss.fps,
                        "frameCount": frame_count,
                    });
                }
            }
            LayerType::Backdrop => {}
            LayerType::Color => {
                let hex = layer.color.as_deref().unwrap_or("#000000");
                let [r, g, b] = hex_to_rgb_f32(hex);
                entry["color"] = serde_json::json!([r, g, b]);
            }
            LayerType::Text => {
                if let Some(ref tc) = layer.text_config {
                    entry["textConfig"] = serde_json::json!({
                        "content":    tc.content,
                        "fontFamily": tc.font_family,
                        "fontSize":   tc.font_size,
                        "color":      tc.color,
                        "align":      text_align_str(&tc.align),
                        "dynamic":    tc.dynamic,
                    });
                }
            }
            LayerType::Shader => {
                // Emit multi-pass info if present.
                if !layer.passes.is_empty() {
                    let pass_arr: Vec<serde_json::Value> = layer
                        .passes
                        .iter()
                        .enumerate()
                        .map(|(i, p)| {
                            let mut fbo_obj: serde_json::Map<String, serde_json::Value> =
                                serde_json::Map::new();
                            for (ch, val) in &p.inputs {
                                if !val.contains('.') {
                                    fbo_obj.insert(ch.to_string(), serde_json::json!(val));
                                }
                            }
                            let mut pass = serde_json::json!({
                                "srcKey": format!("{}:pass{}", layer.id, i + 1),
                                "blend":  blend_mode_to_int(&p.blend_mode),
                                "inputs": fbo_obj,
                            });
                            // The harness divides an input's reported
                            // resolution by this (WE's downscaled effect fbos).
                            if !p.input_scales.is_empty() {
                                pass["input_scales"] = serde_json::json!(p.input_scales);
                            }
                            // Named WE effect fbos read out of order (bokeh's
                            // circle-of-confusion buffer feeds four passes).
                            if let Some(t) = &p.target {
                                pass["target"] = serde_json::json!(t);
                                if let Some(s) = p.target_scale {
                                    pass["targetScale"] = serde_json::json!(s);
                                }
                            }
                            if let Some(t) = &p.source_target {
                                pass["sourceTarget"] = serde_json::json!(t);
                                if let Some(s) = p.source_target_scale {
                                    pass["sourceTargetScale"] = serde_json::json!(s);
                                }
                            }
                            pass
                        })
                        .collect();
                    entry["passes"] = serde_json::json!(pass_arr);
                }
            }
            LayerType::Particle => {
                // JS particle layers emit particleConfig so the harness engine can
                // simulate and render them without a GLSL shader.
                if let Some(ref cfg) = layer.particle_config {
                    let grad: Vec<serde_json::Value> = cfg
                        .color_gradient
                        .iter()
                        .map(
                            |s| serde_json::json!({ "t": s.t, "color": s.color, "alpha": s.alpha }),
                        )
                        .collect();
                    entry["particleConfig"] = serde_json::json!({
                        "count":        cfg.count,
                        "lifetimeMin":  cfg.lifetime[0],
                        "lifetimeMax":  cfg.lifetime[1],
                        "sprite":       cfg.sprite,
                        "gravityX":     cfg.gravity[0],
                        "gravityY":     cfg.gravity[1],
                        "speedMin":     cfg.speed[0],
                        "speedMax":     cfg.speed[1],
                        "sizeStart":    cfg.size[0],
                        "sizeEnd":      cfg.size[1],
                        "colorGradient": grad,
                        "emitterType":  cfg.emitter_type,
                        "rate":         cfg.rate,
                        "sprCols":      cfg.spr_cols,
                        "sprRows":      cfg.spr_rows,
                        "isSequence":   cfg.is_sequence,
                        "velDir":       cfg.vel_dir,
                        "emitterOrigin": cfg.emitter_origin,
                        "emitterRadius": cfg.emitter_radius,
                        "sizeMin":       cfg.size_min,
                        "fadeIn":        cfg.fade_in,
                        "fadeOut":       cfg.fade_out,
                        "spriteScale": cfg.sprite_scale,
                        "birthAngle": cfg.birth_angle,
                        "angularVelocity": cfg.angular_velocity,
                        "turbSpeed":     cfg.turb_speed,
                        "trail":         cfg.trail,
                        "drag":          cfg.drag,
                        "colorChange":   cfg.color_change,
                        "we":            cfg.we,
                    });
                }
            }
        }

        entries.push(entry);
    }

    Ok(serde_json::to_string(&entries).unwrap_or_else(|_| "[]".to_string()))
}

/// Build the SHADER_SOURCES JSON object.
///
/// Keys:
/// - `"layerId"` → GLSL source for pass 0 (from `layer.src`)
/// - `"layerId:pass1"`, `"layerId:pass2"`, … → sources for additional passes
///
/// Particle layers with `particle_config` (JS engine) are skipped entirely.
/// Old-style particle layers with only a GLSL `src` are included as shaders.
fn build_shader_sources_json(manifest: &MuralManifest, wallpaper_dir: &Path) -> Result<String> {
    let mut map: std::collections::HashMap<String, String> = std::collections::HashMap::new();

    for layer in &manifest.layers {
        // JS particle layers: rendered by the harness particle engine, not GLSL.
        if layer.layer_type == LayerType::Particle && layer.particle_config.is_some() {
            // Still include pass sources if present (unusual but possible).
            add_pass_sources(&mut map, &layer.id, &layer.passes, wallpaper_dir)?;
            continue;
        }

        if layer.layer_type != LayerType::Shader && layer.layer_type != LayerType::Particle {
            continue;
        }

        let src = layer
            .src
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("Shader layer '{}' has no src file", layer.id))?;

        let path = wallpaper_dir.join(src);
        let glsl = std::fs::read_to_string(&path)
            .with_context(|| format!("Failed to read shader '{}'", path.display()))?;
        map.insert(layer.id.clone(), glsl);

        // Additional passes (pass indices 1..N stored as "layerId:pass1", etc.)
        add_pass_sources(&mut map, &layer.id, &layer.passes, wallpaper_dir)?;
    }

    Ok(serde_json::to_string(&map).unwrap_or_else(|_| "{}".to_string()))
}

/// Append shader sources for additional passes into `map`.
fn add_pass_sources(
    map: &mut std::collections::HashMap<String, String>,
    layer_id: &str,
    passes: &[ShaderPass],
    wallpaper_dir: &Path,
) -> Result<()> {
    for (i, pass) in passes.iter().enumerate() {
        let path = wallpaper_dir.join(&pass.src);
        let glsl = std::fs::read_to_string(&path).with_context(|| {
            format!("Failed to read pass {} shader '{}'", i + 1, path.display())
        })?;
        map.insert(format!("{}:pass{}", layer_id, i + 1), glsl);
    }
    Ok(())
}

/// Build the PROP_META JS object.
///
/// Format: `"layerId.propKey": { name: "uName", type: "float"|"vec3"|"int", options?: [...] }`
fn build_property_uniform_map(manifest: &MuralManifest) -> String {
    let mut entries: Vec<String> = Vec::new();

    for layer in &manifest.layers {
        if layer.layer_type != LayerType::Shader && layer.layer_type != LayerType::Particle {
            continue;
        }
        // Helper closure to push one property entry.
        let mut push =
            |ns: &str,
             key: &str,
             prop: &PropertyDef,
             script: Option<&String>,
             anim: Option<&crate::wallpaper::manifest::KeyframeTrack>| {
                let glsl_type = match prop.glsl_type() {
                    Some(t) => t,
                    None => return,
                };
                let uniform_name = match prop.uniform_name(key) {
                    Some(n) => n,
                    None => return,
                };
                let ns_key = serde_json::to_string(&format!("{}.{}", ns, key)).unwrap();
                let name_json = serde_json::to_string(&uniform_name).unwrap();
                let type_json = serde_json::to_string(glsl_type).unwrap();
                let options_field = if let PropertyDef::Select { options, .. } = prop {
                    let vals: Vec<String> = options
                        .iter()
                        .map(|o| serde_json::to_string(&o.value).unwrap())
                        .collect();
                    format!(", \"options\": [{}]", vals.join(", "))
                } else {
                    String::new()
                };
                let script_field = script
                    .map(|s| format!(", \"script\": {}", serde_json::to_string(s).unwrap()))
                    .unwrap_or_default();
                let anim_field = anim
                    .map(|a| format!(", \"anim\": {}", serde_json::to_string(a).unwrap()))
                    .unwrap_or_default();
                entries.push(format!(
                    "  {}: {{ \"name\": {}, \"type\": {}{}{}{} }}",
                    ns_key, name_json, type_json, options_field, script_field, anim_field
                ));
            };

        // Layer-level properties → "layerId.key"
        for (key, prop) in &layer.properties {
            push(
                &layer.id,
                key,
                prop,
                layer.property_scripts.get(key),
                layer.property_animations.get(key),
            );
        }

        // Per-pass properties → "layerId:passN.key" (N is 1-indexed, matching srcKey)
        for (i, pass) in layer.passes.iter().enumerate() {
            let pass_ns = format!("{}:pass{}", layer.id, i + 1);
            for (key, prop) in &pass.properties {
                push(
                    &pass_ns,
                    key,
                    prop,
                    pass.property_scripts.get(key),
                    pass.property_animations.get(key),
                );
            }
        }
    }

    format!("{{\n{}\n}}", entries.join(",\n"))
}

/// Build the PROP_VALS JS object of namespaced default property values.
///
/// Format: `{ "layerId.propKey": defaultValue, ... }`
fn build_property_values_json(manifest: &MuralManifest) -> String {
    let mut map: std::collections::HashMap<String, serde_json::Value> =
        std::collections::HashMap::new();

    for layer in &manifest.layers {
        if layer.layer_type != LayerType::Shader && layer.layer_type != LayerType::Particle {
            continue;
        }
        for (key, prop) in &layer.properties {
            map.insert(format!("{}.{}", layer.id, key), prop.default_value());
        }
        // Per-pass properties → "layerId:passN.key"
        for (i, pass) in layer.passes.iter().enumerate() {
            let pass_ns = format!("{}:pass{}", layer.id, i + 1);
            for (key, prop) in &pass.properties {
                map.insert(format!("{}.{}", pass_ns, key), prop.default_value());
            }
        }
    }

    serde_json::to_string(&map).unwrap_or_else(|_| "{}".to_string())
}

// ── Utility helpers ───────────────────────────────────────────────────────────

fn blend_mode_to_int(mode: &BlendMode) -> i32 {
    match mode {
        BlendMode::Normal => 0,
        BlendMode::Add => 1,
        BlendMode::Multiply => 2,
        BlendMode::Screen => 3,
        BlendMode::Overlay => 4,
        BlendMode::SoftLight => 5,
        BlendMode::HardLight => 6,
        BlendMode::Difference => 7,
        BlendMode::Exclusion => 8,
        BlendMode::ColorDodge => 9,
        BlendMode::ColorBurn => 10,
        BlendMode::Lighten => 11,
        BlendMode::Darken => 12,
        // Extended modes (Phase 3b) — IDs 13-20
        BlendMode::Subtract => 13,
        BlendMode::VividLight => 14,
        BlendMode::LinearLight => 15,
        BlendMode::PinLight => 16,
        BlendMode::Hue => 17,
        BlendMode::Saturation => 18,
        BlendMode::Color => 19,
        BlendMode::Luminosity => 20,
    }
}

fn fit_mode_to_int(mode: &VideoFit) -> i32 {
    match mode {
        VideoFit::Cover => 0,
        VideoFit::Contain => 1,
        VideoFit::Stretch => 2,
    }
}

fn layer_type_str(lt: &LayerType) -> &'static str {
    match lt {
        LayerType::Shader => "shader",
        LayerType::Video => "video",
        LayerType::Image => "image",
        LayerType::Color => "color",
        LayerType::Text => "text",
        LayerType::Particle => "particle",
        LayerType::Backdrop => "backdrop",
    }
}

/// Build the VERTEX_SOURCES JSON object (`{ layerId: "vertex shader source" }`).
///
/// Only layers with a `vertex_src` field set are included.
/// The `vertex_src` field is a filename relative to `wallpaper_dir`; this
/// function reads the file contents and embeds them directly.
fn build_vertex_sources_json(manifest: &MuralManifest, wallpaper_dir: &Path) -> String {
    let mut map: serde_json::Map<String, serde_json::Value> = serde_json::Map::new();
    for layer in &manifest.layers {
        if let Some(ref vsrc) = layer.vertex_src {
            let path = wallpaper_dir.join(vsrc);
            if let Ok(glsl) = std::fs::read_to_string(&path) {
                map.insert(layer.id.clone(), serde_json::Value::String(glsl));
            }
        }
    }
    serde_json::to_string(&serde_json::Value::Object(map)).unwrap_or_else(|_| "{}".to_string())
}

/// Puppet-warp meshes keyed by layer id: the layer's `PuppetConfig` with the
/// mesh file's contents inlined as `mesh`. A layer whose file is unreadable is
/// left out and drawn flat.
fn build_puppets_json(manifest: &MuralManifest, wallpaper_dir: &Path) -> String {
    let mut map: serde_json::Map<String, serde_json::Value> = serde_json::Map::new();
    for layer in &manifest.layers {
        let Some(ref p) = layer.puppet else {
            continue;
        };
        let Ok(text) = std::fs::read_to_string(wallpaper_dir.join(&p.src)) else {
            continue;
        };
        let Ok(mesh) = serde_json::from_str::<serde_json::Value>(&text) else {
            continue;
        };
        map.insert(
            layer.id.clone(),
            serde_json::json!({
                "size": p.size,
                "layers": p.layers.iter().map(|l| serde_json::json!({
                    "animation": l.animation,
                    "rate": l.rate,
                    "blend": l.blend,
                    "additive": l.additive,
                })).collect::<Vec<_>>(),
                "mesh": mesh,
            }),
        );
    }
    serde_json::to_string(&serde_json::Value::Object(map)).unwrap_or_else(|_| "{}".to_string())
}

fn text_align_str(align: &super::manifest::TextAlign) -> &'static str {
    match align {
        super::manifest::TextAlign::Left => "left",
        super::manifest::TextAlign::Center => "center",
        super::manifest::TextAlign::Right => "right",
    }
}

fn hex_to_rgb_f32(hex: &str) -> [f32; 3] {
    let s = hex.trim_start_matches('#');
    if s.len() < 6 {
        return [0.0, 0.0, 0.0];
    }
    let r = u8::from_str_radix(&s[0..2], 16).unwrap_or(0) as f32 / 255.0;
    let g = u8::from_str_radix(&s[2..4], 16).unwrap_or(0) as f32 / 255.0;
    let b = u8::from_str_radix(&s[4..6], 16).unwrap_or(0) as f32 / 255.0;
    [r, g, b]
}

/// Build a minimal lwe-compatible `project.json` string.
fn lwe_project_json(title: &str, entry_file: &str) -> String {
    serde_json::json!({
        "title": title,
        "type":  "web",
        "file":  entry_file,
    })
    .to_string()
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wallpaper::manifest::{
        BlendMode, LayerDef, LayerTransform, LayerType, MuralManifest, VideoFit, WallpaperType,
    };
    use std::collections::HashMap;

    /// One-shot helper: regenerate the __scene_harness.html for the Aurora Night demo
    /// wallpaper. Run with: `cargo test bake_aurora_night_demo -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn bake_aurora_night_demo() {
        let dir = dirs::data_local_dir()
            .expect("no local data dir")
            .join("mural/created/aurora-night");
        assert!(
            dir.exists(),
            "aurora-night directory not found at {}",
            dir.display()
        );
        let manifest = MuralManifest::load(&dir).expect("failed to load manifest");
        prepare_scene_wallpaper(&manifest, &dir).expect("failed to generate harness");
        println!("Wrote __scene_harness.html to {}", dir.display());
    }

    /// Bake the demo-transforms wallpaper.
    /// Run with: `cargo test bake_demo_transforms -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn bake_demo_transforms() {
        let dir = dirs::data_local_dir()
            .expect("no local data dir")
            .join("mural/created/demo-transforms");
        assert!(
            dir.exists(),
            "demo-transforms directory not found at {}",
            dir.display()
        );
        let manifest = MuralManifest::load(&dir).expect("failed to load manifest");
        prepare_scene_wallpaper(&manifest, &dir).expect("failed to generate harness");
        println!("Wrote __scene_harness.html to {}", dir.display());
    }

    /// Bake the demo-ichannels wallpaper.
    /// Run with: `cargo test bake_demo_ichannels -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn bake_demo_ichannels() {
        let dir = dirs::data_local_dir()
            .expect("no local data dir")
            .join("mural/created/demo-ichannels");
        assert!(
            dir.exists(),
            "demo-ichannels directory not found at {}",
            dir.display()
        );
        let manifest = MuralManifest::load(&dir).expect("failed to load manifest");
        prepare_scene_wallpaper(&manifest, &dir).expect("failed to generate harness");
        println!("Wrote __scene_harness.html to {}", dir.display());
    }

    /// Bake ALL scene wallpapers in the creator directory.
    /// Run with: `cargo test bake_all_creator_scenes -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn bake_all_creator_scenes() {
        let created = dirs::data_local_dir()
            .expect("no local data dir")
            .join("mural/created");
        for entry in std::fs::read_dir(&created)
            .expect("cannot read created dir")
            .flatten()
        {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let manifest = match MuralManifest::load(&path) {
                Ok(m) => m,
                Err(_) => continue,
            };
            if manifest.wallpaper_type != crate::wallpaper::manifest::WallpaperType::Scene {
                continue;
            }
            match prepare_scene_wallpaper(&manifest, &path) {
                Ok(_) => println!("OK  {}", path.display()),
                Err(e) => println!("ERR {} — {}", path.display(), e),
            }
        }
    }

    fn empty_scene() -> MuralManifest {
        MuralManifest {
            version: "1".to_string(),
            wallpaper_type: WallpaperType::Scene,
            title: "Test Scene".to_string(),
            description: String::new(),
            author: String::new(),
            tags: vec![],
            entry: "__scene_harness.html".to_string(),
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
    fn harness_gates_legacy_bloom_pipeline_on_manifest_setting() {
        let dir = std::path::Path::new(".");
        let ordinary = generate_scene_harness(&empty_scene(), dir).unwrap();
        assert!(ordinary.contains("var LEGACY_BLOOM = null;"));
        assert!(ordinary.contains("LEGACY_BLOOM ? makeFixed(FRAG_BLOOM_EXTRACT"));

        let mut active = empty_scene();
        active.legacy_bloom = Some(crate::wallpaper::manifest::LegacyBloom {
            strength: 0.58,
            threshold: 0.24,
        });
        let bloom = generate_scene_harness(&active, dir).unwrap();
        assert!(bloom.contains("var LEGACY_BLOOM = {\"strength\":0.58,\"threshold\":0.24};"));
        assert!(bloom.contains("if (!renderLegacyBloom(readTex, _uvs, _uvo))"));
    }

    #[test]
    fn additive_composite_weights_straight_alpha_layers_by_alpha() {
        let html = generate_scene_harness(&empty_scene(), std::path::Path::new(".")).unwrap();
        assert!(html.contains("float addOp=uOpacity*(uLayPremul==1?1.0:lay.a);"));
        assert!(html.contains(
            "gl.uniform1i(compProg.uLayPremul, layer.type === \"particle\" || PUPPETS[layer.id] ? 1 : 0);"
        ));
    }

    #[test]
    fn compose_layer_texture_size_reaches_the_harness() {
        let mut scene = empty_scene();
        let mut layer = shader_layer("compose", "c.glsl");
        layer.layer_type = crate::wallpaper::manifest::LayerType::Backdrop;
        layer.texture_size = Some([512.0, 256.0]);
        scene.layers.push(layer);
        let html = generate_scene_harness(&scene, std::path::Path::new(".")).unwrap();
        assert!(html.contains("\"textureSize\":[512.0,256.0]"));
    }

    #[test]
    fn particle_sprites_turn_clockwise_and_keep_their_width() {
        // genericparticle.vert (ComputeParticleTangents/ComputeParticlePosition):
        // right = (cos, -sin), up = (sin, cos) * height / width, then the model
        // matrix, so the particle's turn opposes the object's own angle.
        let html = generate_scene_harness(&empty_scene(), std::path::Path::new(".")).unwrap();
        for line in [
            "inst[ib + 9]  = (m[0] * cr - m[1] * sr) * 2.0;",
            "inst[ib + 10] = -(m[2] * cr - m[3] * sr) * 2.0;",
            "inst[ib + 11] = (m[0] * sr + m[1] * cr) * tRatio * 2.0;",
            "inst[ib + 12] = -(m[2] * sr + m[3] * cr) * tRatio * 2.0;",
            "this.we && this.we.rope ? 2 : (trail || this.we ? 1 : 0)",
        ] {
            assert!(html.contains(line), "{line}");
        }
    }

    #[test]
    fn particle_count_override_scales_emission_and_rate_scales_the_clock() {
        let html = generate_scene_harness(&empty_scene(), std::path::Path::new(".")).unwrap();
        assert!(html.contains("rate: _weNum(e.rate, 5) * this.ov.count,"));
        assert!(html.contains("this._step(Math.min(dt, 0.1) * this.ov.rate);"));
        // Override speed scales the forces too, not only the first velocity.
        assert!(html.contains("spd *= ov.speed;"));
        assert!(html.contains("_weNum(o.scale, 512) * ov.speed"));
        assert!(html.contains("op.speed * ov.speed * 0.05"));
        // A round sphere emitter without a z direction is a flat ring.
        assert!(html.contains("gz = flat ? 0 : _weGauss();"));
    }

    #[test]
    fn harness_uses_float_targets_only_for_hdr_scenes() {
        let dir = std::path::Path::new(".");
        let ordinary = generate_scene_harness(&empty_scene(), dir).unwrap();
        assert!(ordinary.contains("var SCENE_HDR = false;"));
        let mut hdr = empty_scene();
        hdr.hdr = true;
        let html = generate_scene_harness(&hdr, dir).unwrap();
        assert!(html.contains("var SCENE_HDR = true;"));
        assert!(!html.contains("{{SCENE_HDR}}"));
    }

    #[test]
    fn harness_renders_forward_hidden_inputs_without_compositing_or_feedback() {
        let dir = std::env::temp_dir().join(format!("mural-forward-input-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let shader = "#version 300 es\nprecision mediump float; in vec2 vUv; uniform sampler2D iChannel0; out vec4 fragColor; void main(){fragColor=texture(iChannel0,vUv);}";
        std::fs::write(dir.join("consumer.glsl"), shader).unwrap();
        std::fs::write(dir.join("producer-effect.glsl"), shader).unwrap();

        let mut manifest = empty_scene();
        let mut consumer = shader_layer("consumer", "consumer.glsl");
        consumer.inputs.insert(1, "producer-effect".into());
        let mut producer = color_layer("producer", "#ffffff");
        producer.visible = false;
        let mut producer_effect = shader_layer("producer-effect", "producer-effect.glsl");
        producer_effect.visible = false;
        producer_effect.inputs.insert(0, "producer".into());
        let mut ordinary_hidden = color_layer("ordinary-hidden", "#ff0000");
        ordinary_hidden.visible = false;
        // Forward authored order is intentional.
        manifest.layers = vec![consumer, producer, producer_effect, ordinary_hidden];

        let html = generate_scene_harness(&manifest, &dir).unwrap();
        assert!(html.contains("if (!layFbo || !layer.visible) continue;"));
        assert!(html.contains("_renderLayerOffscreen(dep, t, dt, sceneTex)"));
        assert!(html.contains("_layerRenderStateById[_sid] === 2"));
        assert!(html.contains("if (state === 1) return false;"));
        assert!(html.contains("if (_isConsumed || layer.type === \"backdrop\") continue;"));
        let _ = std::fs::remove_dir_all(dir);
    }

    fn shader_layer(id: &str, src: &str) -> LayerDef {
        LayerDef {
            texture_size: None,
            property_scripts: Default::default(),
            property_animations: Default::default(),
            opacity_animation: None,
            opacity_script: None,
            id: id.to_string(),
            name: id.to_string(),
            layer_type: LayerType::Shader,
            src: Some(src.to_string()),
            visible: true,
            opacity: 1.0,
            blend_mode: BlendMode::Normal,
            properties: HashMap::new(),
            loop_video: true,
            fit: VideoFit::Cover,
            muted: false,
            color: None,
            transform: LayerTransform::default(),
            parallax: 0.0,
            we_parallax: None,
            inputs: HashMap::new(),
            mask_id: None,
            sprite_sheet: None,
            puppet: None,
            text_config: None,
            input_configs: HashMap::new(),
            vertex_src: None,
            particle_config: None,
            passes: vec![],
        }
    }

    fn color_layer(id: &str, hex: &str) -> LayerDef {
        LayerDef {
            texture_size: None,
            property_scripts: Default::default(),
            property_animations: Default::default(),
            opacity_animation: None,
            opacity_script: None,
            id: id.to_string(),
            name: id.to_string(),
            layer_type: LayerType::Color,
            src: None,
            visible: true,
            opacity: 0.5,
            blend_mode: BlendMode::Multiply,
            properties: HashMap::new(),
            loop_video: true,
            fit: VideoFit::Cover,
            muted: false,
            color: Some(hex.to_string()),
            transform: LayerTransform::default(),
            parallax: 0.0,
            we_parallax: None,
            inputs: HashMap::new(),
            mask_id: None,
            sprite_sheet: None,
            puppet: None,
            text_config: None,
            input_configs: HashMap::new(),
            vertex_src: None,
            particle_config: None,
            passes: vec![],
        }
    }

    fn image_layer(id: &str, src: &str) -> LayerDef {
        LayerDef {
            texture_size: None,
            property_scripts: Default::default(),
            property_animations: Default::default(),
            opacity_animation: None,
            opacity_script: None,
            id: id.to_string(),
            name: id.to_string(),
            layer_type: LayerType::Image,
            src: Some(src.to_string()),
            visible: true,
            opacity: 1.0,
            blend_mode: BlendMode::Normal,
            properties: HashMap::new(),
            loop_video: false,
            fit: VideoFit::Cover,
            muted: false,
            color: None,
            transform: LayerTransform::default(),
            parallax: 0.0,
            we_parallax: None,
            inputs: HashMap::new(),
            mask_id: None,
            sprite_sheet: None,
            puppet: None,
            text_config: None,
            input_configs: HashMap::new(),
            vertex_src: None,
            particle_config: None,
            passes: vec![],
        }
    }

    fn video_layer(id: &str, src: &str) -> LayerDef {
        LayerDef {
            texture_size: None,
            property_scripts: Default::default(),
            property_animations: Default::default(),
            opacity_animation: None,
            opacity_script: None,
            id: id.to_string(),
            name: id.to_string(),
            layer_type: LayerType::Video,
            src: Some(src.to_string()),
            visible: true,
            opacity: 1.0,
            blend_mode: BlendMode::Normal,
            properties: HashMap::new(),
            loop_video: true,
            fit: VideoFit::Cover,
            muted: true,
            color: None,
            transform: LayerTransform::default(),
            parallax: 0.0,
            we_parallax: None,
            inputs: HashMap::new(),
            mask_id: None,
            sprite_sheet: None,
            puppet: None,
            text_config: None,
            input_configs: HashMap::new(),
            vertex_src: None,
            particle_config: None,
            passes: vec![],
        }
    }

    // ── generate_scene_harness ─────────────────────────────────────────────────

    #[test]
    fn test_empty_scene_generates_ok() {
        let dir = std::env::temp_dir().join("mural_scene_empty_test");
        std::fs::create_dir_all(&dir).unwrap();
        let manifest = empty_scene();
        let html = generate_scene_harness(&manifest, &dir).unwrap();
        assert!(html.contains("LAYERS"), "LAYERS array missing");
        assert!(
            !html.contains("{{LAYER_CONFIG_JSON}}"),
            "placeholder not replaced"
        );
    }

    #[test]
    fn test_user_properties_reach_the_harness() {
        let dir = std::env::temp_dir().join("mural_scene_user_properties_test");
        std::fs::create_dir_all(&dir).unwrap();
        let mut manifest = empty_scene();
        let html = generate_scene_harness(&manifest, &dir).unwrap();
        assert!(html.contains("var USER_PROPERTIES = {};"));

        manifest
            .user_properties
            .insert("timeofday".into(), serde_json::json!(0));
        for html in [
            generate_scene_harness(&manifest, &dir).unwrap(),
            generate_preview_harness(&manifest, &dir).unwrap(),
        ] {
            assert!(html.contains(r#"var USER_PROPERTIES = {"timeofday":0};"#));
        }
    }

    #[test]
    fn test_shader_layer_inlines_source() {
        let dir = std::env::temp_dir().join("mural_scene_shader_test");
        std::fs::create_dir_all(&dir).unwrap();
        let glsl = "void main() { gl_FragColor = vec4(0.0, 0.5, 1.0, 1.0); }";
        std::fs::write(dir.join("bg.glsl"), glsl).unwrap();

        let mut manifest = empty_scene();
        manifest.layers.push(shader_layer("bg", "bg.glsl"));

        let html = generate_scene_harness(&manifest, &dir).unwrap();
        assert!(
            html.contains(glsl),
            "GLSL source not inlined in SHADER_SOURCES"
        );
        assert!(html.contains("\"bg\""), "layer ID not in config");
        assert!(
            !html.contains("{{SHADER_SOURCES_JSON}}"),
            "placeholder not replaced"
        );
    }

    #[test]
    fn test_shader_layer_missing_src_errors() {
        let dir = std::env::temp_dir().join("mural_scene_missing_src_test");
        std::fs::create_dir_all(&dir).unwrap();

        let mut manifest = empty_scene();
        let mut layer = shader_layer("bg", "nonexistent.glsl");
        layer.src = None; // No src set
        manifest.layers.push(layer);

        let result = generate_scene_harness(&manifest, &dir);
        assert!(result.is_err(), "should fail when shader layer has no src");
    }

    #[test]
    fn test_color_layer_injects_rgb() {
        let dir = std::env::temp_dir().join("mural_scene_color_test");
        std::fs::create_dir_all(&dir).unwrap();
        let mut manifest = empty_scene();
        manifest.layers.push(color_layer("tint", "#ff8040"));
        let config = build_layer_config_json(&manifest).unwrap();
        assert!(config.contains("\"color\""), "color field missing");
        assert!(
            config.contains("\"multiply\"") || config.contains("2"),
            "blend mode missing"
        );
    }

    #[test]
    fn test_video_layer_emits_video_element() {
        let mut manifest = empty_scene();
        manifest.layers.push(video_layer("bg", "city.mp4"));
        let html = build_media_elements(&manifest, Path::new("/tmp/test"));
        assert!(html.contains("<video"), "video element missing");
        assert!(html.contains("mural-vid-bg"), "video element ID missing");
        assert!(html.contains("city.mp4"), "video src missing");
    }

    #[test]
    fn test_we_parallax_contract_emits_per_axis_settings() {
        let mut manifest = empty_scene();
        let mut layer = image_layer("depth", "depth.png");
        layer.parallax = 0.0;
        layer.we_parallax = Some(crate::wallpaper::manifest::WeParallax {
            enabled: true,
            amount: 0.03,
            influence: 0.8,
            delay: 2.0,
            depth: [1.0, 0.5],
        });
        manifest.layers.push(layer);
        let value: serde_json::Value =
            serde_json::from_str(&build_layer_config_json(&manifest).unwrap()).unwrap();
        let p = &value[0]["weParallax"];
        assert_eq!(p["enabled"], true);
        assert_eq!(p["depth"], serde_json::json!([1.0, 0.5]));
        assert_eq!(p["amount"], 0.03);
        assert_eq!(value[0]["parallax"], 0.0);
    }

    #[test]
    fn test_opacity_script_reaches_layer_config() {
        // 2164591875: the night layer's alpha is a SceneScript on timeOfDay.
        let mut manifest = empty_scene();
        let mut layer = image_layer("night", "night.png");
        layer.opacity_script = Some("export function update(v) { return 0; }".to_string());
        manifest.layers.push(layer);
        manifest.layers.push(image_layer("day", "day.png"));
        let value: serde_json::Value =
            serde_json::from_str(&build_layer_config_json(&manifest).unwrap()).unwrap();
        assert_eq!(
            value[0]["opacityScript"],
            "export function update(v) { return 0; }"
        );
        assert!(value[1].get("opacityScript").is_none(), "{value}");
    }

    #[test]
    fn test_pass_input_scales_reach_layer_config() {
        // WE's half/quarter-res effect fbos: the harness sizes a pass's render
        // target from the next pass's `input_scales`, so the manifest value
        // must come through the pass JSON (it used to be dropped silently).
        let mut manifest = empty_scene();
        let mut layer = shader_layer("fx", "fx.glsl");
        let pass = |scale: Option<f64>| ShaderPass {
            src: "p.glsl".to_string(),
            blend_mode: BlendMode::Normal,
            inputs: HashMap::new(),
            input_configs: HashMap::new(),
            properties: HashMap::new(),
            property_scripts: HashMap::new(),
            property_animations: HashMap::new(),
            input_scales: scale.map(|s| HashMap::from([(0u8, s)])).unwrap_or_default(),
            target: None,
            target_scale: None,
            source_target: None,
            source_target_scale: None,
        };
        layer.passes = vec![pass(Some(2.0)), pass(None)];
        manifest.layers.push(layer);
        let value: serde_json::Value =
            serde_json::from_str(&build_layer_config_json(&manifest).unwrap()).unwrap();
        let passes = &value[0]["passes"];
        assert_eq!(passes[0]["input_scales"]["0"], 2.0, "{passes}");
        assert!(passes[1].get("input_scales").is_none(), "{passes}");
    }

    #[test]
    fn test_blend_mode_ints() {
        assert_eq!(blend_mode_to_int(&BlendMode::Normal), 0);
        assert_eq!(blend_mode_to_int(&BlendMode::Add), 1);
        assert_eq!(blend_mode_to_int(&BlendMode::Multiply), 2);
        assert_eq!(blend_mode_to_int(&BlendMode::Screen), 3);
        assert_eq!(blend_mode_to_int(&BlendMode::Overlay), 4);
        assert_eq!(blend_mode_to_int(&BlendMode::SoftLight), 5);
        assert_eq!(blend_mode_to_int(&BlendMode::HardLight), 6);
        assert_eq!(blend_mode_to_int(&BlendMode::Difference), 7);
        assert_eq!(blend_mode_to_int(&BlendMode::Exclusion), 8);
        assert_eq!(blend_mode_to_int(&BlendMode::ColorDodge), 9);
        assert_eq!(blend_mode_to_int(&BlendMode::ColorBurn), 10);
        assert_eq!(blend_mode_to_int(&BlendMode::Lighten), 11);
        assert_eq!(blend_mode_to_int(&BlendMode::Darken), 12);
        assert_eq!(blend_mode_to_int(&BlendMode::Subtract), 13);
        assert_eq!(blend_mode_to_int(&BlendMode::VividLight), 14);
        assert_eq!(blend_mode_to_int(&BlendMode::LinearLight), 15);
        assert_eq!(blend_mode_to_int(&BlendMode::PinLight), 16);
        assert_eq!(blend_mode_to_int(&BlendMode::Hue), 17);
        assert_eq!(blend_mode_to_int(&BlendMode::Saturation), 18);
        assert_eq!(blend_mode_to_int(&BlendMode::Color), 19);
        assert_eq!(blend_mode_to_int(&BlendMode::Luminosity), 20);
    }

    #[test]
    fn test_fit_mode_ints() {
        assert_eq!(fit_mode_to_int(&VideoFit::Cover), 0);
        assert_eq!(fit_mode_to_int(&VideoFit::Contain), 1);
        assert_eq!(fit_mode_to_int(&VideoFit::Stretch), 2);
    }

    #[test]
    fn test_layer_config_emits_transform() {
        let mut manifest = empty_scene();
        let mut layer = color_layer("pip", "#0000ff");
        layer.transform = LayerTransform {
            origin: [0.75, 0.25],
            scale: [0.5, 0.5],
            rotation: 30.0,
            anchor: [0.0, 0.0],
        };
        layer.parallax = 0.2;
        manifest.layers.push(layer);

        let config = build_layer_config_json(&manifest).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&config).unwrap();
        let entry = &parsed[0];

        // transform fields present
        assert_eq!(entry["transform"]["origin"][0], 0.75);
        assert_eq!(entry["transform"]["origin"][1], 0.25);
        assert_eq!(entry["transform"]["scale"][0], 0.5);
        assert_eq!(entry["transform"]["rotation"], 30.0);
        assert_eq!(entry["transform"]["anchor"][0], 0.0);
        assert_eq!(entry["parallax"], 0.2);
    }

    #[test]
    fn test_video_layer_emits_fit_mode() {
        let mut manifest = empty_scene();
        let mut layer = video_layer("bg", "city.mp4");
        layer.fit = VideoFit::Contain;
        manifest.layers.push(layer);

        let config = build_layer_config_json(&manifest).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&config).unwrap();
        assert_eq!(parsed[0]["fitMode"], 1, "contain should be fit int 1");
    }

    #[test]
    fn test_image_layer_emits_fit_mode() {
        let mut manifest = empty_scene();
        let mut layer = LayerDef {
            texture_size: None,
            property_scripts: Default::default(),
            property_animations: Default::default(),
            opacity_animation: None,
            opacity_script: None,
            id: "img".to_string(),
            name: "Image".to_string(),
            layer_type: LayerType::Image,
            src: Some("photo.jpg".to_string()),
            visible: true,
            opacity: 1.0,
            blend_mode: BlendMode::Normal,
            properties: HashMap::new(),
            loop_video: true,
            fit: VideoFit::Stretch,
            muted: false,
            color: None,
            transform: LayerTransform::default(),
            parallax: 0.0,
            we_parallax: None,
            inputs: HashMap::new(),
            mask_id: None,
            sprite_sheet: None,
            puppet: None,
            text_config: None,
            input_configs: HashMap::new(),
            vertex_src: None,
            particle_config: None,
            passes: vec![],
        };
        layer.fit = VideoFit::Stretch;
        manifest.layers.push(layer);

        let config = build_layer_config_json(&manifest).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&config).unwrap();
        assert_eq!(parsed[0]["fitMode"], 2, "stretch should be fit int 2");
        assert_eq!(parsed[0]["elId"], "mural-img-img");
    }

    #[test]
    fn test_identity_transform_in_config() {
        let mut manifest = empty_scene();
        manifest.layers.push(shader_layer("bg", "bg.glsl"));
        let config = build_layer_config_json(&manifest).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&config).unwrap();
        let t = &parsed[0]["transform"];
        assert_eq!(t["origin"][0], 0.5, "default origin[0] should be 0.5");
        assert_eq!(t["scale"][0], 1.0, "default scale[0] should be 1.0");
        assert_eq!(t["rotation"], 0.0, "default rotation should be 0.0");
        assert_eq!(parsed[0]["parallax"], 0.0, "default parallax should be 0.0");
    }

    #[test]
    fn test_inputs_emitted_in_layer_config() {
        let mut manifest = empty_scene();
        let mut layer = shader_layer("rain", "rain.glsl");
        layer.inputs.insert(0, "bg".to_string());
        layer.inputs.insert(1, "glow".to_string());
        manifest.layers.push(layer);

        let config = build_layer_config_json(&manifest).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&config).unwrap();
        let entry = &parsed[0];
        assert_eq!(entry["inputs"]["0"], "bg", "iChannel0 mapping missing");
        assert_eq!(entry["inputs"]["1"], "glow", "iChannel1 mapping missing");
    }

    #[test]
    fn test_mask_id_emitted_in_layer_config() {
        let mut manifest = empty_scene();
        let mut layer = color_layer("orb", "#ffffff");
        layer.mask_id = Some("circle_mask".to_string());
        manifest.layers.push(layer);

        let config = build_layer_config_json(&manifest).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&config).unwrap();
        assert_eq!(
            parsed[0]["maskId"], "circle_mask",
            "maskId missing from config"
        );
    }

    #[test]
    fn test_no_inputs_omits_inputs_field() {
        let mut manifest = empty_scene();
        manifest.layers.push(color_layer("bg", "#000000"));
        let config = build_layer_config_json(&manifest).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&config).unwrap();
        assert!(
            parsed[0].get("inputs").is_none(),
            "inputs field should be absent when empty"
        );
    }

    #[test]
    fn test_hex_to_rgb() {
        let [r, g, b] = hex_to_rgb_f32("#ff8000");
        assert!((r - 1.0).abs() < 0.01);
        assert!((g - 0.502).abs() < 0.01);
        assert!((b - 0.0).abs() < 0.01);
    }

    #[test]
    fn test_prop_meta_namespaced() {
        use crate::wallpaper::manifest::PropertyDef;
        let mut manifest = empty_scene();
        let mut layer = shader_layer("rain", "rain.glsl");
        layer.properties.insert(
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
        manifest.layers.push(layer);

        let meta = build_property_uniform_map(&manifest);
        assert!(meta.contains(r#""rain.speed""#), "key should be namespaced");
        assert!(meta.contains("\"name\""), "name field missing");
        assert!(meta.contains("uSpeed"), "uniform name missing");
    }

    #[test]
    fn test_prop_vals_namespaced() {
        use crate::wallpaper::manifest::PropertyDef;
        let mut manifest = empty_scene();
        let mut layer = shader_layer("bg", "bg.glsl");
        layer.properties.insert(
            "speed".to_string(),
            PropertyDef::Slider {
                label: "Speed".to_string(),
                default: 2.5,
                min: 0.0,
                max: 5.0,
                step: None,
                uniform: None,
            },
        );
        manifest.layers.push(layer);

        let vals = build_property_values_json(&manifest);
        let parsed: serde_json::Value = serde_json::from_str(&vals).unwrap();
        assert_eq!(parsed["bg.speed"], serde_json::json!(2.5));
    }

    // ── Sprite sheet tests ─────────────────────────────────────────────────────

    #[test]
    fn test_sprite_sheet_frame_count_zero_defaults_to_cols_times_rows() {
        use crate::wallpaper::manifest::SpriteSheet;
        let mut manifest = empty_scene();
        let mut layer = image_layer("frames", "sheet.png");
        layer.sprite_sheet = Some(SpriteSheet {
            cols: 4,
            rows: 4,
            fps: 12.0,
            frame_count: 0,
        });
        manifest.layers.push(layer);

        let config = build_layer_config_json(&manifest).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&config).unwrap();
        let ss = &parsed[0]["spriteSheet"];
        assert_eq!(ss["cols"], 4, "cols mismatch");
        assert_eq!(ss["rows"], 4, "rows mismatch");
        assert_eq!(ss["fps"], 12.0, "fps mismatch");
        assert_eq!(
            ss["frameCount"], 16,
            "frameCount should default to cols*rows"
        );
    }

    #[test]
    fn test_sprite_sheet_explicit_frame_count_preserved() {
        use crate::wallpaper::manifest::SpriteSheet;
        let mut manifest = empty_scene();
        let mut layer = image_layer("frames", "sheet.png");
        layer.sprite_sheet = Some(SpriteSheet {
            cols: 4,
            rows: 4,
            fps: 24.0,
            frame_count: 12,
        });
        manifest.layers.push(layer);

        let config = build_layer_config_json(&manifest).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&config).unwrap();
        let ss = &parsed[0]["spriteSheet"];
        assert_eq!(
            ss["frameCount"], 12,
            "explicit frame_count should be preserved"
        );
        assert_eq!(ss["fps"], 24.0, "fps mismatch");
    }

    #[test]
    fn test_no_sprite_sheet_omits_field() {
        let mut manifest = empty_scene();
        manifest.layers.push(image_layer("photo", "photo.jpg"));

        let config = build_layer_config_json(&manifest).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&config).unwrap();
        assert!(
            parsed[0].get("spriteSheet").is_none(),
            "spriteSheet field should be absent when not configured"
        );
    }

    #[test]
    fn test_multi_layer_config() {
        let dir = std::env::temp_dir().join("mural_scene_multi_test");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("rain.glsl"), "void main(){}").unwrap();

        let mut manifest = empty_scene();
        manifest.layers.push(video_layer("city", "city.mp4"));
        manifest.layers.push(shader_layer("rain", "rain.glsl"));
        manifest.layers.push(color_layer("tint", "#1a3a5c"));

        let html = generate_scene_harness(&manifest, &dir).unwrap();
        assert!(html.contains("\"city\""), "video layer id missing");
        assert!(html.contains("\"rain\""), "shader layer id missing");
        assert!(html.contains("\"tint\""), "color layer id missing");
        assert!(html.contains("<video"), "video element missing");
    }

    // ── Demo bake helpers (run with: cargo test bake_demo -- --ignored --nocapture) ──

    /// Bake the demo-sprite scene harness.
    ///
    /// Creates a two-layer scene:
    ///   - bg: an aurora plasma shader (provides visual interest)
    ///   - sprites: an image layer configured as a 4×4 sprite sheet at 12 fps
    ///
    /// A real sprite sheet PNG at `~/.local/share/mural/created/demo-sprite/sprite_sheet.png`
    /// is needed at runtime; without it the layer renders black but the harness is valid.
    #[test]
    #[ignore]
    fn bake_demo_sprite_sheet() {
        use crate::wallpaper::manifest::{MuralManifest, SpriteSheet, WallpaperType};

        let dir = dirs::data_local_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("mural/created/demo-sprite");
        std::fs::create_dir_all(&dir).unwrap();

        // Background plasma shader
        let bg_glsl = "\
void main() {
    vec2 uv = vUv;
    float t = iTime * 0.3;
    float v = sin(uv.x * 5.0 + t) * cos(uv.y * 3.0 - t * 0.7)
            + sin(uv.x * 2.5 - t * 0.5) * sin(uv.y * 6.0 + t);
    vec3 col;
    col.r = 0.2 + 0.2 * sin(v + t * 0.8);
    col.g = 0.05 + 0.1 * sin(v * 1.3 - t * 0.6 + 1.5);
    col.b = 0.4 + 0.35 * cos(v * 0.8 + t * 1.2);
    gl_FragColor = vec4(clamp(col, 0.0, 1.0), 1.0);
}";
        std::fs::write(dir.join("bg.glsl"), bg_glsl).unwrap();

        // Sprite sheet layer (4×4 grid, 12 fps, 16 frames).
        // Uses screen blend so black areas are transparent, letting the bg show through.
        // Scaled to 45% and centred, with a light parallax so it drifts with the mouse.
        let mut sprite_layer = image_layer("sprites", "sprite_sheet.png");
        sprite_layer.blend_mode = BlendMode::Screen;
        sprite_layer.transform = LayerTransform {
            origin: [0.5, 0.5],
            scale: [0.45, 0.45],
            rotation: 0.0,
            anchor: [0.5, 0.5],
        };
        sprite_layer.parallax = 0.15;
        sprite_layer.sprite_sheet = Some(SpriteSheet {
            cols: 4,
            rows: 4,
            fps: 12.0,
            frame_count: 0, // all 16 frames
        });

        let manifest = MuralManifest {
            version: "1".to_string(),
            wallpaper_type: WallpaperType::Scene,
            title: "Sprite Sheet Demo".to_string(),
            description: "Demonstrates sprite sheet animation on an image layer.".to_string(),
            author: String::new(),
            tags: vec!["demo".to_string(), "sprite".to_string()],
            entry: "__scene_harness.html".to_string(),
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
            properties: std::collections::HashMap::new(),
            loop_video: true,
            fit: crate::wallpaper::manifest::VideoFit::Cover,
            muted: false,
            layers: vec![shader_layer("bg", "bg.glsl"), sprite_layer],
            groups: vec![],
            property_groups: vec![],
            buffers: vec![],
            source: None,
        };

        let html = generate_scene_harness(&manifest, &dir).unwrap();

        // Verify spriteSheet is in the harness config
        let layers_start = html.find("var LAYERS =").unwrap();
        let layers_end = html[layers_start..].find(";\n").unwrap() + layers_start;
        let layers_json: serde_json::Value =
            serde_json::from_str(&html[layers_start + 12..layers_end]).unwrap();
        let sprite_entry = layers_json
            .as_array()
            .unwrap()
            .iter()
            .find(|l| l["id"] == "sprites")
            .unwrap();
        assert_eq!(sprite_entry["spriteSheet"]["cols"], 4);
        assert_eq!(sprite_entry["spriteSheet"]["frameCount"], 16);

        std::fs::write(dir.join("__scene_harness.html"), &html).unwrap();
        let mural_json = serde_json::to_string_pretty(&manifest).unwrap();
        std::fs::write(dir.join("mural.json"), &mural_json).unwrap();

        println!("Wrote demo-sprite to {}", dir.display());
        println!("Drop a sprite_sheet.png (4×4 grid) into that directory to see animation.");
    }

    /// Bake the demo-particles wallpaper — rain and snow over a night city background.
    /// Run with: `cargo test bake_demo_particles -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn bake_demo_particles() {
        use crate::wallpaper::manifest::{MuralManifest, PropertyDef, WallpaperType};

        let dir = dirs::data_local_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("mural/created/demo-particles");
        std::fs::create_dir_all(&dir).unwrap();

        // Night city background: dark gradient with scattered faint stars
        let bg_glsl = r#"void main() {
    vec2 uv = vUv;
    // Deep navy-to-black gradient
    vec3 sky = mix(vec3(0.01, 0.02, 0.08), vec3(0.05, 0.07, 0.18), uv.y);
    // Cheap star field using hash
    float s = fract(sin(dot(floor(uv * 300.0), vec2(127.1, 311.7))) * 43758.5453);
    float star = s > 0.992 ? s * 0.8 : 0.0;
    gl_FragColor = vec4(sky + star, 1.0);
}"#;
        std::fs::write(dir.join("bg.glsl"), bg_glsl).unwrap();

        // Rain shader — fast vertical streaks with wind drift
        let rain_glsl = r#"void main() {
    const int MAX_COUNT = 500;
    float count = uCount;
    float speed = uSpeed;
    float wind  = uWind;
    vec2 uv = vUv;
    float alpha = 0.0;
    for (int i = 0; i < MAX_COUNT; i++) {
        if (float(i) >= count) break;
        float fi = float(i);
        float seed = fract(sin(fi * 127.1) * 43758.5);
        float seed2 = fract(sin(fi * 311.7) * 13758.5);
        float t = fract(iTime * speed * (0.7 + seed * 0.6) + seed2);
        float x = fract(seed + wind * t * 0.04);
        float y = 1.0 - t;
        float len = 0.025 + seed * 0.035;
        float dx = uv.x - x;
        float dy = uv.y - y;
        // Elongated vertical drop
        float d = abs(dx) * 80.0 + max(0.0, dy) * 20.0 + max(0.0, -dy - len) * 20.0;
        alpha += smoothstep(1.5, 0.0, d) * (0.4 + seed * 0.3);
    }
    alpha = clamp(alpha, 0.0, 1.0);
    gl_FragColor = vec4(uColor * alpha, alpha);
}"#;
        std::fs::write(dir.join("rain.glsl"), rain_glsl).unwrap();

        // Snow shader — gentle drifting dots with sinusoidal sway
        let snow_glsl = r#"void main() {
    const int MAX_COUNT = 300;
    float count = uCount;
    float speed = uSpeed;
    float size  = uSize;
    float wind  = uWind;
    vec2 uv = vUv;
    float alpha = 0.0;
    for (int i = 0; i < MAX_COUNT; i++) {
        if (float(i) >= count) break;
        float fi = float(i);
        float seed  = fract(sin(fi * 127.1) * 43758.5);
        float seed2 = fract(sin(fi * 311.7) * 13758.5);
        float t = fract(iTime * speed * (0.4 + seed * 0.4) + seed2);
        float sway = sin(iTime * (0.5 + seed * 0.5) + fi) * 0.025 * wind;
        float x = fract(seed + sway);
        float y = 1.0 - t;
        float r = size * (0.003 + seed * 0.004);
        float d = distance(uv, vec2(x, y));
        alpha += smoothstep(r, r * 0.3, d) * (0.6 + seed * 0.4);
    }
    alpha = clamp(alpha, 0.0, 1.0);
    gl_FragColor = vec4(1.0, 1.0, 1.0, alpha);
}"#;
        std::fs::write(dir.join("snow.glsl"), snow_glsl).unwrap();

        let mut rain_props: HashMap<String, PropertyDef> = HashMap::new();
        rain_props.insert(
            "uCount".to_string(),
            PropertyDef::Slider {
                label: "Count".to_string(),
                default: 200.0,
                min: 10.0,
                max: 500.0,
                step: Some(1.0),
                uniform: Some("uCount".to_string()),
            },
        );
        rain_props.insert(
            "uSpeed".to_string(),
            PropertyDef::Slider {
                label: "Speed".to_string(),
                default: 0.8,
                min: 0.1,
                max: 3.0,
                step: Some(0.05),
                uniform: Some("uSpeed".to_string()),
            },
        );
        rain_props.insert(
            "uWind".to_string(),
            PropertyDef::Slider {
                label: "Wind".to_string(),
                default: 0.5,
                min: -2.0,
                max: 2.0,
                step: Some(0.05),
                uniform: Some("uWind".to_string()),
            },
        );
        rain_props.insert(
            "uColor".to_string(),
            PropertyDef::Color {
                label: "Color".to_string(),
                default: "#aac8e0".to_string(),
                uniform: Some("uColor".to_string()),
            },
        );

        let mut snow_props: HashMap<String, PropertyDef> = HashMap::new();
        snow_props.insert(
            "uCount".to_string(),
            PropertyDef::Slider {
                label: "Count".to_string(),
                default: 150.0,
                min: 10.0,
                max: 300.0,
                step: Some(1.0),
                uniform: Some("uCount".to_string()),
            },
        );
        snow_props.insert(
            "uSpeed".to_string(),
            PropertyDef::Slider {
                label: "Speed".to_string(),
                default: 0.3,
                min: 0.05,
                max: 1.5,
                step: Some(0.05),
                uniform: Some("uSpeed".to_string()),
            },
        );
        snow_props.insert(
            "uSize".to_string(),
            PropertyDef::Slider {
                label: "Size".to_string(),
                default: 1.0,
                min: 0.2,
                max: 3.0,
                step: Some(0.1),
                uniform: Some("uSize".to_string()),
            },
        );
        snow_props.insert(
            "uWind".to_string(),
            PropertyDef::Slider {
                label: "Wind".to_string(),
                default: 1.0,
                min: 0.0,
                max: 3.0,
                step: Some(0.1),
                uniform: Some("uWind".to_string()),
            },
        );

        let mut rain_layer = shader_layer("rain", "rain.glsl");
        rain_layer.name = "Rain".to_string();
        rain_layer.blend_mode = BlendMode::Screen;
        rain_layer.opacity = 0.85;
        rain_layer.properties = rain_props;

        let mut snow_layer = shader_layer("snow", "snow.glsl");
        snow_layer.name = "Snow".to_string();
        snow_layer.blend_mode = BlendMode::Screen;
        snow_layer.opacity = 0.75;
        snow_layer.properties = snow_props;

        let mut bg_layer = shader_layer("bg", "bg.glsl");
        bg_layer.name = "Night Sky".to_string();

        let manifest = MuralManifest {
            version: "1".to_string(),
            wallpaper_type: WallpaperType::Scene,
            title: "Particle Demo".to_string(),
            description: "Rain and snow particles over a night sky.".to_string(),
            author: String::new(),
            tags: vec!["demo".to_string(), "particles".to_string()],
            entry: "__scene_harness.html".to_string(),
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
            layers: vec![bg_layer, rain_layer, snow_layer],
            groups: vec![],
            property_groups: vec![],
            buffers: vec![],
            source: None,
        };

        let html = generate_scene_harness(&manifest, &dir).unwrap();
        std::fs::write(dir.join("__scene_harness.html"), &html).unwrap();
        let mural_json = serde_json::to_string_pretty(&manifest).unwrap();
        std::fs::write(dir.join("mural.json"), &mural_json).unwrap();

        println!("Wrote demo-particles to {}", dir.display());
    }

    /// Bake the demo-text wallpaper — live clock and date over a gradient background.
    /// Run with: `cargo test bake_demo_text -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn bake_demo_text() {
        use crate::wallpaper::manifest::{MuralManifest, TextAlign, TextConfig, WallpaperType};

        let dir = dirs::data_local_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("mural/created/demo-text");
        std::fs::create_dir_all(&dir).unwrap();

        // Subtle dark gradient background
        let bg_glsl = r#"void main() {
    vec2 uv = vUv;
    vec3 a = vec3(0.06, 0.04, 0.12);
    vec3 b = vec3(0.02, 0.02, 0.07);
    float t = uv.y + 0.15 * sin(uv.x * 2.0 + iTime * 0.1);
    gl_FragColor = vec4(mix(a, b, t), 1.0);
}"#;
        std::fs::write(dir.join("bg.glsl"), bg_glsl).unwrap();

        let mut bg_layer = shader_layer("bg", "bg.glsl");
        bg_layer.name = "Background".to_string();

        // Clock text layer — dynamic (re-renders every frame for live time)
        let mut clock_layer = LayerDef {
            texture_size: None,
            property_scripts: Default::default(),
            property_animations: Default::default(),
            opacity_animation: None,
            opacity_script: None,
            id: "clock".to_string(),
            name: "Clock".to_string(),
            layer_type: LayerType::Text,
            src: None,
            visible: true,
            opacity: 1.0,
            blend_mode: BlendMode::Normal,
            properties: HashMap::new(),
            loop_video: false,
            fit: VideoFit::Cover,
            muted: false,
            color: None,
            transform: LayerTransform {
                origin: [0.5, 0.42],
                scale: [1.0, 1.0],
                rotation: 0.0,
                anchor: [0.5, 0.5],
            },
            parallax: 0.0,
            we_parallax: None,
            inputs: HashMap::new(),
            mask_id: None,
            sprite_sheet: None,
            puppet: None,
            text_config: Some(TextConfig {
                content: "{time}".to_string(),
                font_family: "monospace".to_string(),
                font_size: 120.0,
                color: "#ffffff".to_string(),
                align: TextAlign::Center,
                dynamic: true,
            }),
            input_configs: HashMap::new(),
            vertex_src: None,
            particle_config: None,
            passes: vec![],
        };
        // Subtle drop shadow via a slightly offset, dimmer copy would need a separate
        // layer; keep it simple here.

        // Date + weekday below the clock
        let date_layer = LayerDef {
            texture_size: None,
            property_scripts: Default::default(),
            property_animations: Default::default(),
            opacity_animation: None,
            opacity_script: None,
            id: "date".to_string(),
            name: "Date".to_string(),
            layer_type: LayerType::Text,
            src: None,
            visible: true,
            opacity: 0.7,
            blend_mode: BlendMode::Normal,
            properties: HashMap::new(),
            loop_video: false,
            fit: VideoFit::Cover,
            muted: false,
            color: None,
            transform: LayerTransform {
                origin: [0.5, 0.58],
                scale: [1.0, 1.0],
                rotation: 0.0,
                anchor: [0.5, 0.5],
            },
            parallax: 0.0,
            we_parallax: None,
            inputs: HashMap::new(),
            mask_id: None,
            sprite_sheet: None,
            puppet: None,
            text_config: Some(TextConfig {
                content: "{weekday}, {date}".to_string(),
                font_family: "sans-serif".to_string(),
                font_size: 36.0,
                color: "#c8d8f0".to_string(),
                align: TextAlign::Center,
                dynamic: true,
            }),
            input_configs: HashMap::new(),
            vertex_src: None,
            particle_config: None,
            passes: vec![],
        };

        // Purely cosmetic: make the clock layer's transform a bit different
        clock_layer.parallax = 0.05;

        let manifest = MuralManifest {
            version: "1".to_string(),
            wallpaper_type: WallpaperType::Scene,
            title: "Text Demo".to_string(),
            description: "Live clock and date rendered via Canvas 2D text layers.".to_string(),
            author: String::new(),
            tags: vec!["demo".to_string(), "text".to_string(), "clock".to_string()],
            entry: "__scene_harness.html".to_string(),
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
            layers: vec![bg_layer, clock_layer, date_layer],
            groups: vec![],
            property_groups: vec![],
            buffers: vec![],
            source: None,
        };

        let html = generate_scene_harness(&manifest, &dir).unwrap();
        std::fs::write(dir.join("__scene_harness.html"), &html).unwrap();
        let mural_json = serde_json::to_string_pretty(&manifest).unwrap();
        std::fs::write(dir.join("mural.json"), &mural_json).unwrap();

        println!("Wrote demo-text to {}", dir.display());
    }

    /// Regenerate the __scene_harness.html for an existing mural scene from its mural.json.
    /// Run with: `cargo test regen_harness_from_mural_json -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn regen_harness_from_mural_json() {
        let dir = dirs::data_local_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("mural/created/群樱守望4k");
        let mural_json =
            std::fs::read_to_string(dir.join("mural.json")).expect("mural.json not found");
        let manifest: MuralManifest = serde_json::from_str(&mural_json).expect("parse mural.json");
        let html = generate_scene_harness(&manifest, &dir).expect("generate harness");
        std::fs::write(dir.join("__scene_harness.html"), &html).expect("write harness");
        println!("Regenerated harness at {}", dir.display());
    }

    /// Generate a self-contained preview harness (images inlined as base64) for browser viewing.
    ///
    /// Run with: `cargo test regen_preview_harness -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn regen_preview_harness() {
        let dir = dirs::data_local_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("mural/created/群樱守望4k");
        let mural_json =
            std::fs::read_to_string(dir.join("mural.json")).expect("mural.json not found");
        let manifest: MuralManifest = serde_json::from_str(&mural_json).expect("parse mural.json");
        let html = generate_preview_harness(&manifest, &dir).expect("generate preview harness");
        let out = dir.join("__preview.html");
        std::fs::write(&out, &html).expect("write preview harness");
        println!("Preview harness at {}", out.display());
    }
}
