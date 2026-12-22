//! WE scene wallpaper conversion.

use std::collections::HashMap;
use std::path::Path;

use anyhow::{bail, Context, Result};

use super::blend::object_blend_mode_to_mural;
use super::helpers::{
    check_prop_visibility, copy_preview, create_conversion_dir, read_bytes_from_pkg_or_fs,
    read_text_from_pkg_or_fs, sanitize_layer_id, we_color_to_hex, we_visible, write_manifest,
};
use super::properties::convert_properties;
use super::shader::{convert_we_glsl_ctx, WeGlslContext};
use super::transform::we_transform_to_mural;
use super::types::{
    classify_we_object, ConversionResult, WeEffect, WeEffectFile, WeMaterialFile, WeObject,
    WeObjectType, WeProject, WeProperty, WeScene, WeSceneGeneral,
};
use crate::wallpaper::manifest::{
    BlendMode, LayerDef, LayerGroup, LayerTransform, LayerType, CameraShake, LegacyBloom, MuralManifest, PuppetConfig,
    PuppetLayer, SpriteSheet, TextAlign, TextConfig, VideoFit, WallpaperType, WeParallax,
};
use crate::wallpaper::pkg::PkgArchive;

fn convert_legacy_bloom(general: Option<&WeSceneGeneral>) -> Option<LegacyBloom> {
    let general = general?;
    let enabled = super::types::we_value_to_bool(&general.bloom).unwrap_or(false);
    let hdr = super::types::we_value_to_bool(&general.hdr).unwrap_or(false);
    if !enabled || hdr {
        return None;
    }
    Some(LegacyBloom {
        strength: super::types::we_value_to_f64(&general.bloom_strength).unwrap_or(0.0),
        threshold: super::types::we_value_to_f64(&general.bloom_threshold).unwrap_or(0.0),
    })
}

/// WE camera shake, when enabled with a non-zero amplitude and speed.
fn convert_camera_zoom(
    general: Option<&super::types::WeSceneGeneral>,
) -> Option<crate::wallpaper::manifest::CameraZoom> {
    let zoom = &general?.zoom;
    let anim = super::animation::parse_we_animation(zoom);
    let value = super::types::we_value_to_f64(zoom)
        .filter(|z| *z > 0.0)
        .unwrap_or(1.0);
    (anim.is_some() || value != 1.0)
        .then_some(crate::wallpaper::manifest::CameraZoom { value, anim })
}

/// WE camera paths: `camera.paths` names JSON files of `{"paths": [{duration,
/// transforms: [{timestamp, center, zoom}]}]}`. A path with one keyframe
/// holds the camera there (1355758095 parks its view 85 px below centre).
fn convert_camera_paths(
    camera: &serde_json::Value,
    read: &mut dyn FnMut(&str) -> Option<String>,
) -> Option<Vec<crate::wallpaper::manifest::CameraPathSegment>> {
    use crate::wallpaper::manifest::{CameraPathKey, CameraPathSegment};
    let mut segments = Vec::new();
    for file in camera
        .get("paths")?
        .as_array()?
        .iter()
        .filter_map(|f| f.as_str())
    {
        let Some(json) =
            read(file).and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        else {
            continue;
        };
        for path in json
            .get("paths")
            .and_then(|p| p.as_array())
            .into_iter()
            .flatten()
        {
            let duration = path.get("duration").and_then(|d| d.as_f64()).unwrap_or(0.0);
            let mut keys: Vec<CameraPathKey> = path
                .get("transforms")
                .and_then(|t| t.as_array())
                .into_iter()
                .flatten()
                .filter_map(|k| {
                    let c = super::transform::parse_we_vec3(k.get("center")?)?;
                    Some(CameraPathKey {
                        t: k.get("timestamp").and_then(|t| t.as_f64()).unwrap_or(0.0),
                        center: [c[0], c[1]],
                        zoom: k
                            .get("zoom")
                            .and_then(|z| z.as_f64())
                            .filter(|z| *z > 0.0)
                            .unwrap_or(1.0),
                    })
                })
                .collect();
            keys.sort_by(|a, b| a.t.total_cmp(&b.t));
            if !keys.is_empty() {
                segments.push(CameraPathSegment { duration, keys });
            }
        }
    }
    let idle = segments.iter().all(|s| {
        s.keys
            .iter()
            .all(|k| k.center == [0.0, 0.0] && k.zoom == 1.0)
    });
    (!idle).then_some(segments)
}

fn convert_camera_shake(
    general: Option<&WeSceneGeneral>,
    warnings: &mut Vec<String>,
) -> Option<CameraShake> {
    let general = general?;
    if !super::types::we_value_to_bool(&general.camera_shake).unwrap_or(false) {
        return None;
    }
    let shake = CameraShake {
        amplitude: super::types::we_value_to_f64(&general.camera_shake_amplitude).unwrap_or(0.0),
        speed: super::types::we_value_to_f64(&general.camera_shake_speed).unwrap_or(0.0),
        roughness: super::types::we_value_to_f64(&general.camera_shake_roughness).unwrap_or(0.0),
    };
    if shake.amplitude == 0.0 || shake.speed == 0.0 {
        return None;
    }
    if shake.roughness != 0.0 {
        warnings.push(format!(
            "Camera shake roughness {} is not modelled (measured only at 0); using a smooth shake",
            shake.roughness
        ));
    }
    Some(shake)
}

const IMAGE_LAYER_COMPOSITE_PREFIX: &str = "_rt_imageLayerComposite_";
const IMAGE_LAYER_COMPOSITE_MARKER_PREFIX: &str = "__we_image_layer_composite_object_";

/// WE genericimage2 (VERSION combo) multiplies the sampled texture by the object
/// colour (`color *= g_Color4`). Return the tint as hex, or `None` for the
/// identity (`1 1 1`) so the harness skips a needless white multiply.
fn image_color_tint(color: &serde_json::Value) -> Option<String> {
    we_value_str(color)
        .and_then(super::shader::we_rgb_to_hex)
        .filter(|h| h != "#ffffff")
}

/// Rewrite the `value` of every user-bound `{"user": .., "value": ..}` in the
/// scene to the bound project property's value, as WE does when it loads a
/// wallpaper. A conditional binding (`"user": {"name", "condition"}`) is
/// true when the property equals the condition (2582757782's scene combo
/// shows only the layers of the selected scene). The snapshot's type is
/// kept: a colour stays a string, a visibility flag a bool.
fn resolve_user_bindings(v: &mut serde_json::Value, props: &HashMap<String, WeProperty>) {
    use serde_json::Value;
    match v {
        Value::Array(a) => a.iter_mut().for_each(|x| resolve_user_bindings(x, props)),
        Value::Object(o) => {
            let resolved = match (o.get("user"), o.get("value")) {
                (Some(user), Some(snapshot)) => {
                    let (name, condition) = match user {
                        Value::String(n) => (Some(n.as_str()), None),
                        Value::Object(u) => {
                            (u.get("name").and_then(|n| n.as_str()), u.get("condition"))
                        }
                        _ => (None, None),
                    };
                    let prop = name
                        .and_then(|n| props.get(n))
                        .and_then(|p| p.value.as_ref());
                    let as_text = |x: &Value| match x {
                        Value::String(s) => s.trim().to_string(),
                        other => other.to_string(),
                    };
                    match (prop, condition) {
                        (Some(p), Some(c)) => Some(Value::Bool(as_text(p) == as_text(c))),
                        (Some(p), None) => Some(match (snapshot, p) {
                            // A slider bound to a vector fills every component
                            // (2866924725's blur scale "3 3" from one slider).
                            (Value::String(t), Value::Number(n)) => Value::String(
                                vec![n.to_string(); t.split_whitespace().count().max(1)].join(" "),
                            ),
                            (Value::Number(_), Value::String(s)) => s
                                .trim()
                                .parse::<f64>()
                                .ok()
                                .and_then(serde_json::Number::from_f64)
                                .map(Value::Number)
                                .unwrap_or_else(|| snapshot.clone()),
                            (Value::Bool(_), Value::Number(n)) => {
                                Value::Bool(n.as_f64().unwrap_or(0.0) != 0.0)
                            }
                            (Value::Number(_), Value::Bool(b)) => Value::from(*b as i32),
                            (Value::String(_), Value::String(_))
                            | (Value::Number(_), Value::Number(_))
                            | (Value::Bool(_), Value::Bool(_)) => p.clone(),
                            _ => snapshot.clone(),
                        }),
                        _ => None,
                    }
                }
                _ => None,
            };
            if let Some(r) = resolved {
                o.insert("value".into(), r);
            }
            for (k, x) in o.iter_mut() {
                if k != "user" {
                    resolve_user_bindings(x, props);
                }
            }
        }
        _ => {}
    }
}

/// The project's property values as scene scripts see them in
/// `engine.userProperties`. Combo values are stored as strings ("1"), but
/// scripts compare them as numbers (2911866381's `timeofday != 0`), so a
/// string holding a finite number becomes that number; colours ("r g b") and
/// text stay strings. Properties without a value are left out.
fn script_user_properties(
    props: &HashMap<String, WeProperty>,
) -> serde_json::Map<String, serde_json::Value> {
    props
        .iter()
        .filter_map(|(name, prop)| {
            let value = match prop.value.as_ref()? {
                serde_json::Value::String(s) => s
                    .trim()
                    .parse::<f64>()
                    .ok()
                    .filter(|n| n.is_finite())
                    .map(|n| {
                        if n.fract() == 0.0 && n.abs() < 1e15 {
                            serde_json::Value::from(n as i64)
                        } else {
                            serde_json::Value::from(n)
                        }
                    })
                    .unwrap_or_else(|| serde_json::Value::String(s.clone())),
                other => other.clone(),
            };
            Some((name.clone(), value))
        })
        .collect()
}

/// A plain string, or the `value` of a user-bound `{"user": ..., "value": ...}`
/// (2426410957's floor colour; read as absent, it drew white).
fn we_value_str(v: &serde_json::Value) -> Option<&str> {
    v.get("value").unwrap_or(v).as_str()
}

/// WE `copybackground` is a bool flag (absent => false), unlike `visible` which
/// defaults to true. Accept a plain bool or a `{value: bool}` property wrapper.
fn we_copies_background(v: &serde_json::Value) -> bool {
    match v {
        serde_json::Value::Bool(b) => *b,
        serde_json::Value::Object(o) => {
            o.get("value").and_then(|v| v.as_bool()).unwrap_or(false)
        }
        _ => false,
    }
}

/// A solid layer that copies the background and carries visible effects is a
/// composite context for other layers to sample, not a drawn overlay: WE skips
/// its final composite. Solid layers without effects still draw (they are plain
/// colour fills), and non-solid copybackground images draw normally.
fn solid_composite_context(obj: &WeObject) -> bool {
    matches!(obj.image.as_deref(), Some("models/util/solidlayer.json"))
        && we_copies_background(&obj.copybackground)
        && obj.effects.iter().flatten().any(|e| we_visible(&e.visible))
}

/// WE built-in models that sample the scene composite beneath them (the input of
/// their effects) instead of an image. `projectlayer.json` is the editor's "Full
/// Composition Layer": the compose material, autosized to the project.
/// An explicit WE `size` with a zero (or negative) axis.
fn has_zero_size(size: &serde_json::Value) -> bool {
    let v = size.get("value").unwrap_or(size);
    let parts: Vec<f64> = match v {
        serde_json::Value::String(s) => s
            .split_whitespace()
            .filter_map(|p| p.parse().ok())
            .collect(),
        serde_json::Value::Array(a) => a.iter().filter_map(|x| x.as_f64()).collect(),
        _ => return false,
    };
    parts.len() >= 2 && (parts[0] <= 0.0 || parts[1] <= 0.0)
}

/// A model that declares `"solidlayer": true` is a solid colour layer, even
/// under a workshop path (3319542538's solid_instance_model, whose material
/// is one of WE's built-in assets and not in the package).
fn model_is_solid(pkg: &mut PkgArchive, we_dir: &Path, model_path: &str) -> bool {
    model_path.ends_with(".json")
        && read_text_from_pkg_or_fs(pkg, we_dir, model_path)
            .ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
            .is_some_and(|m| m["solidlayer"] == true)
}

/// A child's origin, scale and angles are relative to its parent (3602874264's
/// particles at `-291 -31` around their tree). Rewrite them as scene values:
/// origin = parent.origin + R(parent) * (parent.scale * child.origin).
fn resolve_parent_transforms(mut objects: Vec<WeObject>) -> Vec<WeObject> {
    use super::transform::parse_we_vec3;
    type World = ([f64; 3], [f64; 3], [f64; 3]); // origin, scale, angles
    fn world(
        id: u64,
        by_id: &HashMap<u64, usize>,
        objs: &[WeObject],
        memo: &mut HashMap<u64, World>,
        depth: u32,
    ) -> Option<World> {
        if let Some(w) = memo.get(&id) {
            return Some(*w);
        }
        let o = &objs[*by_id.get(&id)?];
        let local_o = parse_we_vec3(&o.origin).unwrap_or([0.0; 3]);
        let local_s = parse_we_vec3(&o.scale).unwrap_or([1.0; 3]);
        let local_a = parse_we_vec3(&o.angles).unwrap_or([0.0; 3]);
        let w = match o.parent {
            Some(p) if depth < 32 => {
                let (po, ps, pa) = world(p, by_id, objs, memo, depth + 1)?;
                let (x, y) = (local_o[0] * ps[0], local_o[1] * ps[1]);
                let (c, s) = (pa[2].cos(), pa[2].sin());
                (
                    [po[0] + c * x - s * y, po[1] + s * x + c * y, po[2] + local_o[2] * ps[2]],
                    [local_s[0] * ps[0], local_s[1] * ps[1], local_s[2] * ps[2]],
                    [local_a[0] + pa[0], local_a[1] + pa[1], local_a[2] + pa[2]],
                )
            }
            _ => (parse_we_vec3(&o.origin)?, local_s, local_a),
        };
        memo.insert(id, w);
        Some(w)
    }
    let by_id: HashMap<u64, usize> =
        objects.iter().enumerate().filter_map(|(i, o)| Some((o.id?, i))).collect();
    let mut memo = HashMap::new();
    let mut updates = Vec::new();
    for (i, o) in objects.iter().enumerate() {
        if let (Some(id), Some(_)) = (o.id, o.parent) {
            if let Some(w) = world(id, &by_id, &objects, &mut memo, 0) {
                updates.push((i, w));
            }
        }
    }
    let put = |v: &mut serde_json::Value, x: [f64; 3]| {
        let text = serde_json::Value::String(format!("{} {} {}", x[0], x[1], x[2]));
        match v {
            serde_json::Value::Object(m) => {
                m.insert("value".into(), text);
            }
            _ => *v = text,
        }
    };
    for (i, (o, s, a)) in updates {
        put(&mut objects[i].origin, o);
        put(&mut objects[i].scale, s);
        put(&mut objects[i].angles, a);
    }
    objects
}

/// WE draws nothing under a hidden parent. 3415190399's disabled "Launcher
/// Dock" group (visible = {"user":"enabled","value":false}) left its 26
/// children drawn over the scene.
fn hide_children_of_hidden(mut objects: Vec<WeObject>) -> Vec<WeObject> {
    let parent: HashMap<u64, Option<u64>> =
        objects.iter().filter_map(|o| Some((o.id?, o.parent))).collect();
    let hidden: std::collections::HashSet<u64> = objects
        .iter()
        .filter(|o| !we_visible(&o.visible))
        .filter_map(|o| o.id)
        .collect();
    for o in objects.iter_mut() {
        let mut p = o.parent;
        let mut hops = 0;
        while let Some(id) = p {
            if hidden.contains(&id) {
                o.visible = serde_json::Value::Bool(false);
                break;
            }
            hops += 1;
            if hops > 64 {
                break;
            }
            p = parent.get(&id).copied().flatten();
        }
    }
    objects
}

/// A compose/full-composition layer is a layer when its effects draw the
/// scene beneath it, or when another object samples its composite: Ender
/// Jellyfish 3140318938 tints and adds hidden, effect-less composition layers
/// 1857 and 2330 into its background. Dropping them left those blend inputs
/// unbound (Mural's scene ~2x too bright).
fn backdrop_is_needed(has_effects: bool, composite_referenced: bool) -> bool {
    has_effects || composite_referenced
}

fn is_backdrop_model(path: &str) -> bool {
    matches!(
        path,
        "models/util/composelayer.json"
            | "models/util/fullscreenlayer.json"
            | "models/util/projectlayer.json"
    )
}

/// Recognize the verified WE layer-local render-target form. Other render-target
/// names remain unsupported and continue through ordinary asset resolution.
pub(super) fn image_layer_composite_object_id(texture: &str) -> Option<u64> {
    texture
        .strip_prefix(IMAGE_LAYER_COMPOSITE_PREFIX)?
        .strip_suffix("_a")?
        .parse()
        .ok()
}

pub(super) fn image_layer_composite_marker(object_id: u64) -> String {
    format!("{IMAGE_LAYER_COMPOSITE_MARKER_PREFIX}{object_id}")
}

fn marker_object_id(input: &str) -> Option<u64> {
    input
        .strip_prefix(IMAGE_LAYER_COMPOSITE_MARKER_PREFIX)?
        .parse()
        .ok()
}

/// Resolve forward `_rt_imageLayerComposite_<id>_a` references after conversion.
/// The target is the object's final effect output, with scene placement removed
/// so consumers sample its layer-local UV texture. Hidden targets remain hidden;
/// the harness renders them only when reached as an input dependency.
fn resolve_image_layer_composite_inputs(
    layers: &mut [LayerDef],
    objects: &HashMap<u64, (usize, usize, String)>,
    warnings: &mut Vec<String>,
) {
    let mut referenced_objects = std::collections::HashSet::new();

    for layer in layers.iter_mut() {
        let consumer_id = layer.id.clone();
        let mut resolve = |inputs: &mut HashMap<u8, String>| {
            inputs.retain(|channel, input| {
                let Some(object_id) = marker_object_id(input) else {
                    return true;
                };
                let Some((_, _, terminal)) = objects.get(&object_id) else {
                    warnings.push(format!(
                        "Layer '{}': iChannel{} references unresolved image-layer composite object {} — neutral input used",
                        consumer_id, channel, object_id
                    ));
                    return false;
                };
                if terminal == &consumer_id {
                    warnings.push(format!(
                        "Layer '{}': iChannel{} image-layer composite reference would feed back into itself — neutral input used",
                        consumer_id, channel
                    ));
                    return false;
                }
                *input = terminal.clone();
                referenced_objects.insert(object_id);
                true
            });
        };
        resolve(&mut layer.inputs);
        for pass in &mut layer.passes {
            resolve(&mut pass.inputs);
        }
    }

    for object_id in referenced_objects {
        if let Some((start, end, terminal)) = objects.get(&object_id) {
            if let Some(layer) = layers.get_mut(*end - 1) {
                debug_assert_eq!(&layer.id, terminal);
                layer.transform = LayerTransform::default();
                layer.parallax = 0.0;
                layer.we_parallax = None;
            }
            warnings.push(format!(
                "Object {object_id}: resolved as a layer-local image composite input (hidden state preserved)"
            ));
            debug_assert!(*start < *end);
        }
    }
}

fn convert_we_parallax(
    general: Option<&WeSceneGeneral>,
    depth: &serde_json::Value,
) -> Option<WeParallax> {
    let depth = super::transform::parse_we_vec2(depth)?;
    let general = general?;
    Some(WeParallax {
        enabled: super::types::we_value_to_bool(&general.camera_parallax).unwrap_or(false),
        amount: super::types::we_value_to_f64(&general.camera_parallax_amount).unwrap_or(0.0),
        influence: super::types::we_value_to_f64(&general.camera_parallax_mouse_influence)
            .unwrap_or(1.0),
        delay: super::types::we_value_to_f64(&general.camera_parallax_delay)
            .unwrap_or(0.0)
            .max(0.0),
        depth,
    })
}

/// The scene objects that its scripts look up by name
/// (`thisScene.getLayer("SharedAngle1")`), with their transform, visibility
/// and object-level scripts, so the harness can give scripts a live layer.
fn script_layer_objects(scene: &serde_json::Value) -> Vec<serde_json::Value> {
    let text = scene.to_string();
    let re = regex::Regex::new(r#"getLayer\(\s*\\?["']([^"'\\]+)\\?["']\s*\)"#).unwrap();
    let names: std::collections::BTreeSet<String> =
        re.captures_iter(&text).map(|c| c[1].to_string()).collect();
    let Some(objects) = scene.get("objects").and_then(|o| o.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for name in &names {
        let Some(obj) = objects
            .iter()
            .find(|o| o.get("name").and_then(|n| n.as_str()) == Some(name.as_str()))
        else {
            continue;
        };
        let vec3 = |k: &str, d: [f64; 3]| {
            obj.get(k)
                .and_then(super::transform::parse_we_vec3)
                .unwrap_or(d)
        };
        let field = |k: &str| obj.get(k).map(|v| v.get("value").unwrap_or(v));
        let visible = field("visible").and_then(|v| v.as_bool()).unwrap_or(true);
        let scripts: serde_json::Map<String, serde_json::Value> =
            ["origin", "angles", "scale", "visible", "alpha"]
                .iter()
                .filter_map(|k| {
                    let src = obj.get(*k)?.get("script")?.as_str()?;
                    Some((k.to_string(), serde_json::Value::String(src.to_string())))
                })
                .collect();
        out.push(serde_json::json!({
            "name": name,
            "origin": vec3("origin", [0.0, 0.0, 0.0]),
            "angles": vec3("angles", [0.0, 0.0, 0.0]),
            "scale": vec3("scale", [1.0, 1.0, 1.0]),
            "visible": visible,
            "scripts": scripts,
        }));
    }
    out
}

pub fn convert_scene(we_dir: &Path, project: &WeProject) -> Result<ConversionResult> {
    let mut warnings = Vec::new();
    let title = project.title.as_deref().unwrap_or("Converted Wallpaper");
    let dest = create_conversion_dir(title)?;

    // Open the scene package: named after the project's `file` (`gifscene.json`
    // ships as `gifscene.pkg`), usually `scene.pkg`.
    let stem = project
        .file
        .as_deref()
        .and_then(|f| std::path::Path::new(f).file_stem())
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "scene".into());
    let scene_file = format!("{stem}.json");
    let pkg_path = [we_dir.join(format!("{stem}.pkg")), we_dir.join("scene.pkg")]
        .into_iter()
        .find(|p| p.exists())
        .unwrap_or_else(|| we_dir.join("scene.pkg"));
    if !pkg_path.exists() {
        bail!("{stem}.pkg not found in '{}'", we_dir.display());
    }

    let mut pkg = PkgArchive::open(&pkg_path)
        .with_context(|| format!("Failed to open scene.pkg in '{}'", we_dir.display()))?;

    // Parse scene.json from inside the archive
    let scene_bytes = match pkg
        .read_file(&scene_file)
        .context("Failed to read the scene from its pkg")?
    {
        Some(b) => b,
        None => pkg
            .read_file("scene.json")
            .context("Failed to read scene.json from pkg")?
            .with_context(|| format!("{scene_file} not found inside {}", pkg_path.display()))?,
    };
    let scene_json = String::from_utf8_lossy(&scene_bytes);
    // User-bound values start from the wallpaper's property values, not the
    // snapshot each binding carries (2582757782's water tint is bound to
    // "coloring", blue, but its snapshot says red).
    let scene_json = match (
        project.general.as_ref().and_then(|g| g.properties.as_ref()),
        serde_json::from_str::<serde_json::Value>(&scene_json),
    ) {
        (Some(props), Ok(mut v)) if !props.is_empty() => {
            resolve_user_bindings(&mut v, props);
            v.to_string()
        }
        _ => scene_json.into_owned(),
    };
    // Objects whose composite another object samples
    // (`_rt_imageLayerComposite_<id>_a` in a pass texture).
    let composite_referenced: std::collections::HashSet<u64> =
        regex::Regex::new(&format!(r"{IMAGE_LAYER_COMPOSITE_PREFIX}(\d+)_a"))
            .unwrap()
            .captures_iter(&scene_json)
            .filter_map(|c| c[1].parse().ok())
            .collect();
    let scene: WeScene = serde_json::from_str(&scene_json)
        .map_err(|e| anyhow::anyhow!("Failed to parse scene.json: {e}"))?;
    let script_layers = serde_json::from_str::<serde_json::Value>(&scene_json)
        .map(|v| script_layer_objects(&v))
        .unwrap_or_default();

    // Determine canvas dimensions
    let (canvas_w, canvas_h) = {
        let proj = scene
            .general
            .as_ref()
            .and_then(|g| g.orthogonal_projection.as_ref())
            .or_else(|| {
                project
                    .general
                    .as_ref()
                    .and_then(|g| g.orthogonal_projection.as_ref())
            });
        match proj {
            Some(p) if p.auto != Some(true) => (p.width, p.height),
            _ => (1920.0, 1080.0),
        }
    };

    // Convert objects to layers + groups
    let mut layers: Vec<LayerDef> = Vec::new();
    let mut groups: Vec<LayerGroup> = Vec::new();
    let objects = resolve_parent_transforms(hide_children_of_hidden(
        scene.objects.unwrap_or_default(),
    ));
    let scene_general = scene.general.as_ref();
    if let Some(layer) = scene_general.and_then(clear_color_layer) {
        layers.push(layer);
    }
    // object id -> [first layer, one-past-last layer, final effect output id]
    let mut object_outputs: HashMap<u64, (usize, usize, String)> = HashMap::new();

    for obj in &objects {
        let object_layer_start = layers.len();
        let obj_type = classify_we_object(obj);
        let obj_name = obj.name.clone().unwrap_or_else(|| "unnamed".to_string());
        let obj_id = obj.id.unwrap_or(0);
        let layer_id = sanitize_layer_id(&format!("obj-{obj_id}"));

        // WE `copybackground` is a bool flag (absent => false), unlike `visible`.
        // A solid layer that copies the background and carries visible effects
        // is a composite context for other layers, not a drawn overlay.
        // Only when something samples it: 3141421197's single solid layer is
        // a full-scene shader generator that nothing references, and hiding it
        // left only the clear colour.
        let hide_solid_composite_context = solid_composite_context(obj)
            && composite_referenced.contains(&obj_id);

        // Track layer IDs produced by this object for group assignment.
        let mut obj_layer_ids: Vec<String> = Vec::new();
        // The layer that stands for the object when it is sampled, if not
        // its last one.
        let mut object_output: Option<String> = None;

        match obj_type {
            WeObjectType::Image => {
                let mut image_layer_idx: Option<usize> = None;
                // Warn if this object's visibility is property-driven.
                check_prop_visibility(&obj.visible, &obj_name, &mut warnings);

                // Try to resolve image file from model chain
                let mut image_failed = false;
                if let Some(image_path) = &obj.image {
                    let has_effects = obj.effects.iter().flatten().any(|e| we_visible(&e.visible));
                    // WE's builtin util models are not images: a solid layer is
                    // a flat colour; a compose/fullscreen layer is the scene
                    // beneath it, as the input of its effects (a separator
                    // without effects draws nothing).
                    let solid = image_path == "models/util/solidlayer.json"
                        || model_is_solid(&mut pkg, we_dir, image_path);
                    let resolved = match image_path.as_str() {
                        // A solid layer sized 0 in either axis draws nothing
                        // (3357402729's "Player Options" is 0x0 and would
                        // otherwise fill the canvas white).
                        _ if solid && has_zero_size(&obj.size) => Ok(None),
                        _ if solid => {
                            let hex = we_value_str(&obj.color)
                                .and_then(super::shader::we_rgb_to_hex)
                                .unwrap_or_else(|| "#ffffff".to_string());
                            Ok(Some((LayerType::Color, None, Some(hex), None)))
                        }
                        p if is_backdrop_model(p) => {
                            if backdrop_is_needed(has_effects, composite_referenced.contains(&obj_id)) {
                                Ok(Some((LayerType::Backdrop, None, None, None)))
                            } else {
                                Ok(None)
                            }
                        }
                        _ => extract_image_layer_animated(
                            &mut pkg,
                            we_dir,
                            &dest,
                            image_path,
                            &layer_id,
                            &mut warnings,
                        )
                        .map(|o| {
                            // WE genericimage2 (VERSION combo) tints the texture by
                            // the object colour (`color *= g_Color4`). Mural dropped
                            // this; restore it for non-white tints (e.g. the red
                            // "Moon Glow" overlay in 2801953171).
                            // A video texture (flag 32) was extracted as an MP4;
                            // the harness draws it as a looping, muted video.
                            o.map(|(src, sprite)| {
                                let t = if src.ends_with(".mp4") { LayerType::Video } else { LayerType::Image };
                                (t, Some(src), image_color_tint(&obj.color), sprite)
                            })
                        }),
                    };
                    let builtin = image_path.starts_with("models/util/");
                    match resolved {
                        Ok(None) if builtin => {}
                        Ok(Some((layer_type, src_name, color, sprite_sheet))) => {
                            // With a pixel size, the texture is stretched into a
                            // size×scale box (not fit to the canvas).
                            let sized = super::transform::we_sized_transform(
                                &obj.origin,
                                &obj.scale,
                                &obj.angles,
                                &obj.size,
                                canvas_w,
                                canvas_h,
                            );
                            let fit = if sized.is_some() {
                                VideoFit::Stretch
                            } else {
                                VideoFit::Cover
                            };
                            let mut transform = sized.unwrap_or_else(|| {
                                we_transform_to_mural(
                                    &obj.origin,
                                    &obj.scale,
                                    &obj.angles,
                                    canvas_w,
                                    canvas_h,
                                )
                            });
                            transform.anchor =
                                super::transform::we_alignment_anchor(&obj.alignment);
                            let we_parallax =
                                convert_we_parallax(scene_general, &obj.parallax_depth);
                            let muted = layer_type == LayerType::Video;
                            let puppet = if layer_type == LayerType::Image {
                                extract_puppet(
                                    &mut pkg,
                                    we_dir,
                                    &dest,
                                    image_path,
                                    &layer_id,
                                    obj,
                                    &mut warnings,
                                )
                            } else {
                                None
                            };
                            // A compose layer's effects read a texture of its
                            // object size, not the screen.
                            let texture_size = (layer_type == LayerType::Backdrop)
                                .then(|| super::transform::parse_we_size(&obj.size))
                                .flatten();
                            let layer = LayerDef {
                                texture_size,
                                property_scripts: Default::default(),
                                property_animations: Default::default(),
                                opacity_animation: obj.alpha.animation.clone(),
                                opacity_script: obj.alpha.script.clone(),
                                id: layer_id.clone(),
                                name: obj_name.clone(),
                                layer_type,
                                src: src_name,
                                visible: we_visible(&obj.visible),
                                opacity: obj.alpha.value.unwrap_or(1.0),
                                blend_mode: obj
                                    .color_blend_mode
                                    .as_f64()
                                    .map(|m| object_blend_mode_to_mural(m as u32))
                                    .unwrap_or_default(),
                                properties: HashMap::new(),
                                loop_video: true,
                                fit,
                                muted,
                                color,
                                transform,
                                parallax: 0.0,
                                we_parallax,
                                inputs: HashMap::new(),
                                mask_id: None,
                                sprite_sheet,
                                puppet,
                                text_config: None,
                                input_configs: HashMap::new(),
                                vertex_src: None,
                                particle_config: None,
                                passes: vec![],
                            };
                            obj_layer_ids.push(layer_id.clone());
                            image_layer_idx = Some(layers.len());
                            layers.push(layer);
                        }
                        Ok(None) => {
                            image_failed = true;
                            warnings.push(format!(
                                "Object '{}' ({}): image not extractable, skipped with its effects",
                                obj_name, image_path
                            ));
                        }
                        Err(e) => {
                            image_failed = true;
                            warnings.push(format!(
                                "Object '{}' ({}): image extraction failed, skipped with its effects: {}",
                                obj_name, image_path, e
                            ));
                        }
                    }
                }

                // Extract shader effects attached to this image object.
                // Each effect becomes a single shader layer with multi-pass support.
                // Without the image there is nothing to apply them to: their input
                // would name a layer that does not exist, and the chain drew over
                // the whole scene (3319542538 went black).
                if let Some(effects) = obj.effects.as_ref().filter(|_| !image_failed) {
                    let mut prev_layer_id = layer_id.clone();
                    for effect in effects {
                        // Hidden effects (`"visible": false`, or a property
                        // whose default is off) are not applied by WE.
                        if !we_visible(&effect.visible) {
                            continue;
                        }
                        if let Some(effect_file) = &effect.file {
                            let eff_fallback = {
                                let p = Path::new(effect_file.as_str());
                                p.parent()
                                    .and_then(|d| d.file_name())
                                    .and_then(|n| n.to_str())
                                    .filter(|n| !n.is_empty() && *n != "effects")
                                    .unwrap_or_else(|| {
                                        p.file_stem().and_then(|s| s.to_str()).unwrap_or("effect")
                                    })
                            };
                            let eff_name = effect
                                .name
                                .as_deref()
                                .filter(|n| !n.is_empty())
                                .unwrap_or(eff_fallback);
                            check_prop_visibility(&effect.visible, eff_name, &mut warnings);
                            let eff_id_base = sanitize_layer_id(&format!(
                                "{}-{}",
                                layer_id,
                                sanitize_layer_id(eff_name)
                            ));
                            let existing_ids: std::collections::HashSet<&str> =
                                layers.iter().map(|l: &LayerDef| l.id.as_str()).collect();
                            let eff_id = if !existing_ids.contains(eff_id_base.as_str()) {
                                eff_id_base
                            } else {
                                let mut n = 2u32;
                                loop {
                                    let candidate = format!("{}-{}", eff_id_base, n);
                                    if !existing_ids.contains(candidate.as_str()) {
                                        break candidate;
                                    }
                                    n += 1;
                                }
                            };

                            let effect_passes = super::effects::extract_effect_pipeline(
                                &mut pkg,
                                we_dir,
                                &dest,
                                effect_file,
                                effect,
                                &eff_id,
                                &prev_layer_id,
                                obj_id,
                                None, // object blend mode on the image layer
                                // A solid layer's effects run at its own size in WE.
                                obj.image
                                    .as_deref()
                                    .filter(|i| *i == "models/util/solidlayer.json")
                                    .and_then(|_| super::transform::parse_we_size(&obj.size)),
                                &mut warnings,
                            );

                            if let Some(first_pass) = effect_passes.first() {
                                // Build a single shader layer from the passes.
                                // Pass 0 → LayerDef.src / inputs; passes[1..] → LayerDef.passes.
                                let eff_layer = LayerDef {
                                    texture_size: None,
                                    id: eff_id.clone(),
                                    name: effect
                                        .name
                                        .as_deref()
                                        .filter(|n| !n.is_empty())
                                        .map(|s| s.to_string())
                                        .unwrap_or_else(|| eff_name.to_string()),
                                    layer_type: LayerType::Shader,
                                    src: Some(first_pass.src.clone()),
                                    visible: true,
                                    opacity: 1.0,
                                    blend_mode: effect_passes
                                        .last()
                                        .map(|p| p.blend_mode.clone())
                                        .unwrap_or(BlendMode::Normal),
                                    properties: first_pass.properties.clone(),
                                    property_scripts: first_pass.property_scripts.clone(),
                                    property_animations: first_pass.property_animations.clone(),
                                    opacity_animation: None,
                                    opacity_script: None,
                                    loop_video: true,
                                    fit: VideoFit::Cover,
                                    muted: false,
                                    color: None,
                                    transform: LayerTransform::default(),
                                    parallax: 0.0,
                                    we_parallax: None,
                                    inputs: first_pass.inputs.clone(),
                                    mask_id: None,
                                    sprite_sheet: None,
                                    puppet: None,
                                    text_config: None,
                                    input_configs: first_pass.input_configs.clone(),
                                    vertex_src: None,
                                    particle_config: None,
                                    passes: effect_passes[1..].to_vec(),
                                };
                                prev_layer_id = eff_id.clone();
                                obj_layer_ids.push(eff_id);
                                layers.push(eff_layer);
                            }
                        }
                    }
                }
                // Effects run in the object's own texture space (as in WE): the
                // image and intermediate effects stay full-canvas so masks line
                // up, and the object's placement moves to the last effect.
                if let Some(img) = image_layer_idx {
                    let last = layers.len() - 1;
                    if last > img {
                        // A backdrop keeps its placement too: it is the region
                        // of the scene it captures.
                        let placed = if layers[img].layer_type == LayerType::Backdrop {
                            layers[img].transform.clone()
                        } else {
                            std::mem::take(&mut layers[img].transform)
                        };
                        layers[last].transform = placed;
                        // Camera parallax belongs at the same final placement as
                        // the transform; leaving it on the input would offset the
                        // source and the effected result twice.
                        layers[last].we_parallax = layers[img].we_parallax.take();
                        // Likewise the object's alpha: the image layer is only an
                        // input to its effects; the last effect is what is drawn.
                        layers[last].opacity = std::mem::replace(&mut layers[img].opacity, 1.0);
                        layers[last].opacity_animation = layers[img].opacity_animation.take();
                        layers[last].opacity_script = layers[img].opacity_script.take();
                        // colorBlendMode composites the finished layer too.
                        if layers[img].blend_mode != BlendMode::Normal {
                            layers[last].blend_mode = std::mem::take(&mut layers[img].blend_mode);
                        }
                    }
                }
            }
            WeObjectType::Sound => {
                let filenames = extract_sound_files(
                    obj.sound.as_ref().unwrap(),
                    &mut pkg,
                    we_dir,
                    &dest,
                    &mut warnings,
                );
                if filenames.is_empty() {
                    warnings.push(format!(
                        "Object '{}': sound object has no extractable audio files — skipped",
                        obj_name
                    ));
                } else {
                    warnings.push(format!(
                        "Object '{}': sound object — copied {} file(s) ({}) but sound layers \
                         are not yet supported in Mural",
                        obj_name,
                        filenames.len(),
                        filenames.join(", ")
                    ));
                }
            }
            WeObjectType::Particle => {
                if let Some(particle_val) = &obj.particle {
                    // The system's layer, then its static child systems'.
                    let mut ctx = super::particles::ParticleContext {
                        pkg: &mut pkg,
                        we_dir,
                        dest: &dest,
                        warnings: &mut warnings,
                        canvas_w,
                        canvas_h,
                    };
                    let system = super::particles::convert_particle_system(
                        particle_val,
                        obj,
                        &layer_id,
                        &obj_name,
                        &mut ctx,
                    );
                    if !system.is_empty() {
                        // Whatever samples this object sees its own system.
                        object_output = Some(layer_id.clone());
                    }
                    for mut layer in system {
                        layer.we_parallax = convert_we_parallax(scene_general, &obj.parallax_depth);
                        obj_layer_ids.push(layer.id.clone());
                        layers.push(layer);
                    }
                } else {
                    warnings.push(format!(
                        "Object '{}': particle object with no data — skipped",
                        obj_name
                    ));
                }
            }
            WeObjectType::Text => {
                if let Some(mut layer) = convert_text_object(
                    obj,
                    &layer_id,
                    &obj_name,
                    &obj.visible,
                    obj.alpha.value,
                    canvas_w,
                    canvas_h,
                    &mut warnings,
                ) {
                    layer.we_parallax = convert_we_parallax(scene_general, &obj.parallax_depth);
                    obj_layer_ids.push(layer_id.clone());
                    layers.push(layer);
                }
            }
            WeObjectType::Unknown => {
                // Say what was left out: fidelity rates a dropped drawable
                // object major, a light minor, and an empty group not at all.
                let has_effects = obj.effects.as_ref().is_some_and(|e| !e.is_empty());
                if obj.light.is_some() {
                    warnings.push(format!(
                        "Object '{obj_name}': light source not modelled (it lights only 3D-lit materials), left out"
                    ));
                } else if obj.shape.is_none() && obj.model.is_none() && !has_effects {
                    warnings.push(format!("Object '{obj_name}': group with nothing to draw"));
                } else {
                    warnings.push(format!("Object '{obj_name}': unrecognized object type, skipped"));
                }
            }
        }

        // A hidden object hides everything it produced: its effect layers too
        // (a hidden compose layer's effect would otherwise draw over the scene).
        if !we_visible(&obj.visible) || hide_solid_composite_context {
            for l in layers.iter_mut().filter(|l| obj_layer_ids.contains(&l.id)) {
                l.visible = false;
            }
        }

        if let Some(terminal) = object_output.as_ref().or(obj_layer_ids.last()) {
            object_outputs.insert(obj_id, (object_layer_start, layers.len(), terminal.clone()));
        }

        // Create a group when the object produced 2+ layers (image + effects).
        if obj_layer_ids.len() > 1 {
            groups.push(LayerGroup {
                id: format!("{}-group", layer_id),
                name: obj_name.clone(),
                collapsed: false,
                layers: obj_layer_ids,
            });
        }
    }

    // WE allows these offscreen inputs to point forward in authored stacking
    // order. Resolve only after every object's final effect output is known.
    resolve_image_layer_composite_inputs(&mut layers, &object_outputs, &mut warnings);

    // Map global properties
    let properties = convert_properties(project, &mut warnings);
    let preview_name = copy_preview(project, we_dir, &dest);

    let manifest = MuralManifest {
        version: "1".to_string(),
        wallpaper_type: WallpaperType::Scene,
        title: title.to_string(),
        description: project.description.clone().unwrap_or_default(),
        author: String::new(),
        tags: project.tags.clone().unwrap_or_default(),
        entry: "__scene_harness.html".to_string(),
        preview: preview_name,
        audio: false,
        audio_gain: None,
        scene_size: Some([canvas_w, canvas_h]),
        legacy_bloom: convert_legacy_bloom(scene_general),
        camera_shake: convert_camera_shake(scene_general, &mut warnings),
        camera_zoom: convert_camera_zoom(scene_general),
        hdr: scene_general
            .and_then(|g| super::types::we_value_to_bool(&g.hdr))
            .unwrap_or(false),
        camera_path: convert_camera_paths(&scene.camera, &mut |p| {
            read_text_from_pkg_or_fs(&mut pkg, we_dir, p).ok()
        }),
        media: false,
        disable_dmabuf: false,
        script_layers,
        user_properties: project
            .general
            .as_ref()
            .and_then(|g| g.properties.as_ref())
            .map(script_user_properties)
            .unwrap_or_default(),
        properties,
        loop_video: true,
        fit: VideoFit::Cover,
        muted: false,
        layers,
        groups,
        property_groups: Vec::new(),
        buffers: vec![],
        source: None,
    };
    write_manifest(&dest, &manifest)?;

    Ok(ConversionResult {
        path: dest.to_string_lossy().into_owned(),
        warnings,
    })
}

// ── Image / shader extraction ─────────────────────────────────────────────────

/// A model's puppet warp, if it has one: the `.mdl` the model names is
/// parsed and written beside the manifest as `<layer>-puppet.json`, and the
/// object's `animationlayers` become the animations to play. The mesh is in
/// the object's pixel `size`.
fn extract_puppet(
    pkg: &mut PkgArchive,
    we_dir: &Path,
    dest: &Path,
    model_path: &str,
    layer_id: &str,
    obj: &WeObject,
    warnings: &mut Vec<String>,
) -> Option<PuppetConfig> {
    let model: serde_json::Value =
        serde_json::from_str(&read_text_from_pkg_or_fs(pkg, we_dir, model_path).ok()?).ok()?;
    let mdl_path = model.get("puppet")?.as_str()?.to_string();
    let bytes = match read_bytes_from_pkg_or_fs(pkg, we_dir, &mdl_path) {
        Ok(Some(b)) => b,
        _ => {
            warnings.push(format!(
                "Puppet '{mdl_path}': not found in pkg or filesystem — drawn flat"
            ));
            return None;
        }
    };
    let puppet = match super::puppet::parse(&bytes) {
        Ok(p) => p,
        Err(e) => {
            warnings.push(format!("Puppet '{mdl_path}': {e} — drawn flat"));
            return None;
        }
    };
    let Some(size) = super::transform::parse_we_size(&obj.size) else {
        warnings.push(format!(
            "Puppet '{mdl_path}': object has no size — drawn flat"
        ));
        return None;
    };
    let src = format!("{layer_id}-puppet.json");
    if let Err(e) = std::fs::write(dest.join(&src), puppet.harness_json().to_string()) {
        warnings.push(format!(
            "Puppet '{mdl_path}': cannot write {src}: {e} — drawn flat"
        ));
        return None;
    }
    let layers = obj
        .animationlayers
        .iter()
        .filter(|l| we_visible(&l.visible))
        .filter_map(|l| {
            Some(PuppetLayer {
                animation: u32::try_from(l.animation?).ok()?,
                rate: l.rate.value.unwrap_or(1.0),
                blend: l.blend.value.unwrap_or(1.0),
                additive: l.additive.unwrap_or(false),
            })
        })
        .collect();
    Some(PuppetConfig { src, size, layers })
}

/// Attempt to extract a texture from the model→material→texture chain inside
/// the pkg.  Returns the filename within `dest` if successful, or `None` if
/// the texture is in a format we cannot extract (e.g. `.tex` / TEXV).
pub fn extract_image_layer(
    pkg: &mut PkgArchive,
    we_dir: &Path,
    dest: &Path,
    model_path: &str,
    layer_id: &str,
    warnings: &mut Vec<String>,
) -> Result<Option<String>> {
    Ok(extract_image_layer_animated(pkg, we_dir, dest, model_path, layer_id, warnings)?.map(|(src, _)| src))
}

/// [`extract_image_layer`], plus the sprite sheet of an animated (IsGif)
/// texture. The sheet is cropped to its frame grid so that the harness's
/// 1/cols x 1/rows cells line up (2391441510 used 3600x3000 of 4096x4096).
pub fn extract_image_layer_animated(
    pkg: &mut PkgArchive,
    we_dir: &Path,
    dest: &Path,
    model_path: &str,
    layer_id: &str,
    warnings: &mut Vec<String>,
) -> Result<Option<(String, Option<SpriteSheet>)>> {
    // Try to read model JSON from pkg or filesystem
    let model_json = read_text_from_pkg_or_fs(pkg, we_dir, model_path)?;
    let model_val: serde_json::Value = serde_json::from_str(&model_json)
        .with_context(|| format!("Failed to parse model JSON '{}'", model_path))?;

    // model.json → .material path
    let material_path = model_val
        .get("material")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("model.json '{}' has no 'material' field", model_path))?;

    // material.json → texture path
    let material_json = read_text_from_pkg_or_fs(pkg, we_dir, material_path)
        .with_context(|| format!("Cannot read material '{}'", material_path))?;
    let material_val: serde_json::Value = serde_json::from_str(&material_json)
        .with_context(|| format!("Failed to parse material JSON '{}'", material_path))?;

    // Find the first texture in the passes[0].textures array
    let texture_path = material_val
        .get("passes")
        .and_then(|p| p.as_array())
        .and_then(|arr| arr.first())
        .and_then(|pass| pass.get("textures"))
        .and_then(|t| t.as_array())
        .and_then(|arr| arr.first())
        .and_then(|v| v.as_str())
        .unwrap_or("");

    if texture_path.is_empty() {
        return Ok(None);
    }

    // Extract standard image formats: png, jpg, jpeg, gif, webp, bmp
    let ext = Path::new(texture_path)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    // Standard image formats are copied as-is; anything else is a WE texture
    // name with an implicit .tex — including names with dots in them
    // ("wallpapersden.com_the-lonely-tree"), whose "extension" is not one.
    let supported = ["png", "jpg", "jpeg", "gif", "webp", "bmp"];
    // A material names a compiled texture even when that name ends in an
    // image extension: 2080289164's "image0.png" is materials/image0.png.tex.
    let compiled = if texture_path.ends_with(".tex") {
        None
    } else {
        read_bytes_from_pkg_or_fs(pkg, we_dir, &format!("materials/{texture_path}.tex"))?
    };
    if compiled.is_some() || texture_path.ends_with(".tex") || !supported.contains(&ext.as_str()) {
        let found = match compiled {
            Some(d) => Some(d),
            None => read_bytes_from_pkg_or_fs(pkg, we_dir, texture_path)?,
        };
        let tex_data = match found {
            Some(d) => d,
            None => {
                warnings.push(format!(
                    "Texture '{}': not found in pkg or filesystem — skipped",
                    texture_path
                ));
                return Ok(None);
            }
        };
        let p = Path::new(texture_path);
        let name = if texture_path.ends_with(".tex") {
            p.file_stem()
        } else {
            p.file_name()
        };
        let basename = format!(
            "{}-{}",
            layer_id,
            name.map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "texture".to_string())
        );
        return match crate::wallpaper::tex::extract_color_tex(&tex_data, dest, &basename, warnings)?
        {
            Some(out_path) => {
                let grid = crate::wallpaper::tex::parse_sprite_grid(&tex_data);
                if grid.is_none() {
                    if let Some(r) = crate::wallpaper::tex::parse_first_frame(&tex_data) {
                        crop_to_first_frame(&out_path, r, warnings);
                    }
                }
                let sprite = grid.and_then(|g| crop_to_sprite_grid(&out_path, &g, warnings));
                Ok(Some((
                    out_path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    sprite,
                )))
            }
            None => Ok(None),
        };
    }

    // Derive output filename
    let out_filename = format!(
        "{}-{}",
        layer_id,
        Path::new(texture_path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| format!("texture.{}", ext))
    );
    let out_path = dest.join(&out_filename);

    // Try pkg first, then filesystem
    let found = pkg
        .extract_file(texture_path, &out_path)
        .with_context(|| format!("Failed to extract '{}' from pkg", texture_path))?;

    if !found {
        // Try filesystem
        let fs_path = we_dir.join(texture_path);
        if fs_path.exists() {
            std::fs::copy(&fs_path, &out_path)
                .with_context(|| format!("Failed to copy '{}'", fs_path.display()))?;
        } else {
            return Ok(None);
        }
    }

    Ok(Some((out_filename, None)))
}

/// Extract an auxiliary effect texture (iChannel1/2/3) from the pkg.
pub fn extract_effect_texture(
    pkg: &mut PkgArchive,
    dest: &Path,
    layer_id: &str,
    channel: u8,
    tex_ref: &str,
    warnings: &mut Vec<String>,
) -> Result<Option<(String, crate::wallpaper::manifest::InputConfig)>> {
    use crate::wallpaper::manifest::{InputConfig, TextureFilter, TextureWrap};
    // Try "materials/{tex_ref}.tex" first, then a stem match within the pkg.
    // Effect shaders also reference built-in shared textures (e.g.
    // "util/clouds_256", "util/noise") that ship with the Wallpaper Engine
    // install rather than the wallpaper package — fall back to those so the
    // channel is bound instead of left sampling garbage (which floods effects
    // like fire/refraction to white).
    let with_prefix = format!("materials/{}.tex", tex_ref);
    let data = if let Some(d) = pkg.read_file(&with_prefix)? {
        d
    } else if let Some(d) = pkg.read_file_by_name_or_stem(&format!("materials/{}", tex_ref))? {
        d
    } else if let Some(d) = super::assets::read_we_builtin_texture(tex_ref) {
        d
    } else {
        warnings.push(format!(
            "Effect texture '{}' (iChannel{}) not found in pkg or WE assets — skipped",
            tex_ref, channel
        ));
        return Ok(None);
    };

    let stem = Path::new(tex_ref)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| format!("ch{}", channel));
    let basename = format!("{}-ch{}-{}", layer_id, channel, stem);

    // Sampler state from the .tex flags: ClampUVs unset (the WE default for
    // tileable noise/cloud/flow textures) → repeat so the shader's UV*scale
    // sampling tiles instead of smearing the clamped edge.
    let (clamp, nearest) = crate::wallpaper::tex::parse_tex_flags(&data).unwrap_or((true, false));
    let cfg = InputConfig {
        wrap: if clamp {
            TextureWrap::ClampToEdge
        } else {
            TextureWrap::Repeat
        },
        filter: if nearest {
            TextureFilter::Nearest
        } else {
            TextureFilter::Linear
        },
    };

    match crate::wallpaper::tex::extract_tex(&data, dest, &basename, warnings) {
        Ok(Some(out_path)) => Ok(Some((
            out_path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            cfg,
        ))),
        Ok(None) => Ok(None),
        Err(e) => {
            warnings.push(format!(
                "Effect texture '{}' (iChannel{}): decode error: {} — skipped",
                tex_ref, channel, e
            ));
            Ok(None)
        }
    }
}

/// Extract a GLSL shader from a WE effect, following the full chain:
/// effect.json → material.json → shaders/{stem}.frag
pub fn extract_shader_layer(
    pkg: &mut PkgArchive,
    _we_dir: &Path,
    dest: &Path,
    effect_file: &str,
    effect: &WeEffect,
    layer_id: &str,
    prev_layer_id: &str,
    warnings: &mut Vec<String>,
) -> Result<Option<LayerDef>> {
    let display_name: std::borrow::Cow<str> = effect
        .name
        .as_deref()
        .filter(|n| !n.is_empty())
        .map(std::borrow::Cow::Borrowed)
        .unwrap_or_else(|| {
            let dir_name = Path::new(effect_file)
                .parent()
                .and_then(|d| d.file_name())
                .and_then(|n| n.to_str())
                .filter(|n| !n.is_empty() && *n != "effects")
                .unwrap_or(effect_file);
            std::borrow::Cow::Borrowed(dir_name)
        });

    // ── Step 1: Read and parse the effect JSON ────────────────────────────────
    let effect_bytes = match pkg.read_file(effect_file)? {
        Some(b) => b,
        None => {
            warnings.push(format!(
                "Effect '{}': effect.json not found in pkg — skipped",
                display_name
            ));
            return Ok(None);
        }
    };
    let effect_json: WeEffectFile = match serde_json::from_slice(&effect_bytes) {
        Ok(v) => v,
        Err(e) => {
            warnings.push(format!(
                "Effect '{}': failed to parse effect.json: {} — skipped",
                display_name, e
            ));
            return Ok(None);
        }
    };

    // ── Step 2: Resolve the material path ─────────────────────────────────────
    let material_path = match effect_json
        .passes
        .first()
        .and_then(|p| p.material.as_deref())
    {
        Some(m) => m.to_string(),
        None => {
            warnings.push(format!(
                "Effect '{}': no material in effect.json passes — skipped",
                display_name
            ));
            return Ok(None);
        }
    };

    // ── Step 3: Read and parse the material JSON ──────────────────────────────
    let material_bytes = match pkg.read_file(&material_path)? {
        Some(b) => b,
        None => {
            warnings.push(format!(
                "Effect '{}': material '{}' not found in pkg — skipped",
                display_name, material_path
            ));
            return Ok(None);
        }
    };
    let material_json: WeMaterialFile = match serde_json::from_slice(&material_bytes) {
        Ok(v) => v,
        Err(e) => {
            warnings.push(format!(
                "Effect '{}': failed to parse material '{}': {} — skipped",
                display_name, material_path, e
            ));
            return Ok(None);
        }
    };

    // ── Step 4: Resolve the shader stem and GLSL file path ───────────────────
    let shader_stem = match material_json
        .passes
        .first()
        .and_then(|p| p.shader.as_deref())
    {
        Some(s) => s.to_string(),
        None => {
            warnings.push(format!(
                "Effect '{}': no shader in material '{}' — skipped",
                display_name, material_path
            ));
            return Ok(None);
        }
    };

    let frag_path = format!("shaders/{}.frag", shader_stem);
    let shader_bytes = match pkg.read_file(&frag_path)? {
        Some(b) => b,
        None => {
            warnings.push(format!(
                "Effect '{}': shader '{}' not found in pkg — skipped",
                display_name, frag_path
            ));
            return Ok(None);
        }
    };
    let shader_src = String::from_utf8_lossy(&shader_bytes).into_owned();

    // ── Step 5: Resolve texture assignments for this effect pass ─────────────
    let mat_textures: &[serde_json::Value] = material_json
        .passes
        .first()
        .map(|p| p.textures.as_slice())
        .unwrap_or(&[]);
    let scene_pass = effect.passes.as_ref().and_then(|ps| ps.first());
    let scene_textures: &[serde_json::Value] =
        scene_pass.map(|p| p.textures.as_slice()).unwrap_or(&[]);

    // Build assigned_slots: slot N is true when scene or material supplies a texture.
    let max_tex = mat_textures.len().max(scene_textures.len()).min(8);
    let assigned_slots: Vec<bool> = (0..max_tex)
        .map(|i| {
            let sv = scene_textures.get(i).unwrap_or(&serde_json::Value::Null);
            let mv = mat_textures.get(i).unwrap_or(&serde_json::Value::Null);
            !sv.is_null() || !mv.is_null()
        })
        .collect();

    // Raw vertex source (for array-varying tap reconstruction in the fragment).
    let raw_vertex_src = pkg
        .read_file(&format!("shaders/{}.vert", shader_stem))
        .ok()
        .flatten()
        .map(|b| String::from_utf8_lossy(&b).into_owned());

    // ── Step 6: Convert WE GLSL conventions to Mural's ───────────────────────
    let glsl_ctx = WeGlslContext {
        combo_overrides: scene_pass.map(|p| p.combos.clone()).unwrap_or_default(),
        const_shader_values: scene_pass
            .map(|p| p.const_shader_values.clone())
            .unwrap_or_default(),
        assigned_slots,
        // Shaders come from a pkg archive; use the WE dir as the base so that
        // any loose .h files sitting next to project.json can be resolved.
        base_dir: Some(_we_dir.to_path_buf()),
        vertex_src: raw_vertex_src,
    };
    let (converted, extracted_props, issues) = convert_we_glsl_ctx(&shader_src, &glsl_ctx);
    let mut property_scripts = super::shader::scripted_material_uniforms(&shader_src, &glsl_ctx);
    property_scripts.retain(|k, _| extracted_props.contains_key(k));
    let property_animations =
        super::shader::animated_material_uniforms(&shader_src, &glsl_ctx, &extracted_props);

    let glsl_filename = format!("{}.glsl", layer_id);
    let glsl_path = dest.join(&glsl_filename);

    std::fs::write(&glsl_path, &converted)
        .with_context(|| format!("Failed to write shader '{}'", glsl_path.display()))?;

    for issue in &issues {
        warnings.push(format!(
            "Effect '{}' ({}): {}",
            display_name, frag_path, issue
        ));
    }
    if issues.is_empty() {
        warnings.push(format!(
            "Effect '{}': shader auto-converted from '{}' — review recommended",
            display_name, frag_path
        ));
    }

    // ── Step 6b: Read and convert vertex shader if present ────────────────────
    let vertex_src =
        super::vertex::read_and_convert_vertex_shader(pkg, &shader_stem, None, Some(_we_dir))
            .and_then(|vert_src| {
                let vert_filename = format!("{}.vert", layer_id);
                match std::fs::write(dest.join(&vert_filename), &vert_src) {
                    Ok(()) => Some(vert_filename),
                    Err(e) => {
                        warnings.push(format!(
                            "Effect '{}': failed to write vertex shader: {}",
                            display_name, e
                        ));
                        None
                    }
                }
            });

    // ── Step 7: Build iChannel inputs ─────────────────────────────────────────
    let mut inputs: HashMap<u8, String> = HashMap::new();
    let mut input_configs: HashMap<u8, crate::wallpaper::manifest::InputConfig> = HashMap::new();
    inputs.insert(0u8, prev_layer_id.to_string());

    let max_ch = mat_textures.len().max(scene_textures.len()).min(4);
    for ch in 1..max_ch {
        let val = scene_textures.get(ch).unwrap_or(&serde_json::Value::Null);
        let val = if val.is_null() {
            mat_textures.get(ch).unwrap_or(&serde_json::Value::Null)
        } else {
            val
        };
        if let Some(tex_ref) = val.as_str() {
            if let Some((filename, cfg)) =
                extract_effect_texture(pkg, dest, layer_id, ch as u8, tex_ref, warnings)?
            {
                inputs.insert(ch as u8, filename);
                input_configs.insert(ch as u8, cfg);
            }
        }
    }

    let layer = LayerDef {
        texture_size: None,
        id: layer_id.to_string(),
        name: effect
            .name
            .as_deref()
            .filter(|n| !n.is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| layer_id.to_string()),
        layer_type: LayerType::Shader,
        src: Some(glsl_filename),
        visible: true,
        opacity: 1.0,
        blend_mode: BlendMode::Normal,
        properties: extracted_props,
        property_scripts,
        property_animations,
        opacity_animation: None,
        opacity_script: None,
        loop_video: true,
        fit: VideoFit::Cover,
        muted: false,
        color: None,
        transform: LayerTransform::default(),
        parallax: 0.0,
        we_parallax: None,
        inputs,
        mask_id: None,
        sprite_sheet: None,
        puppet: None,
        text_config: None,
        input_configs,
        vertex_src,
        particle_config: None,
        passes: vec![],
    };
    Ok(Some(layer))
}

// ── Sound extraction ──────────────────────────────────────────────────────────

/// Extract audio files referenced by a WE sound object.
pub fn extract_sound_files(
    sound_val: &serde_json::Value,
    pkg: &mut PkgArchive,
    we_dir: &Path,
    dest: &Path,
    warnings: &mut Vec<String>,
) -> Vec<String> {
    let entries: Vec<&serde_json::Value> = if let Some(arr) = sound_val.as_array() {
        arr.iter().collect()
    } else {
        vec![sound_val]
    };

    let mut copied = Vec::new();

    for entry in entries {
        let filename = match entry.get("filename").and_then(|v| v.as_str()) {
            Some(f) if !f.is_empty() => f,
            _ => continue,
        };

        let dest_name = Path::new(filename)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| filename.to_string());
        let dest_path = dest.join(&dest_name);

        let found = (|| -> anyhow::Result<bool> {
            if let Some(bytes) = pkg.read_file(filename)? {
                std::fs::write(&dest_path, &bytes)?;
                return Ok(true);
            }
            let fs_src = we_dir.join(filename);
            if fs_src.exists() {
                std::fs::copy(&fs_src, &dest_path)?;
                return Ok(true);
            }
            Ok(false)
        })();

        match found {
            Ok(true) => copied.push(dest_name),
            Ok(false) => warnings.push(format!(
                "Sound file '{}': not found in pkg or WE directory — skipped",
                filename
            )),
            Err(e) => warnings.push(format!(
                "Sound file '{}': copy failed: {} — skipped",
                filename, e
            )),
        }
    }

    copied
}

// ── Text layer conversion ─────────────────────────────────────────────────────

/// Convert a WE text object into a Mural `LayerType::Text` layer.
pub fn convert_text_object(
    obj: &WeObject,
    layer_id: &str,
    obj_name: &str,
    visible_val: &serde_json::Value,
    alpha: Option<f64>,
    canvas_w: f64,
    canvas_h: f64,
    warnings: &mut Vec<String>,
) -> Option<LayerDef> {
    let text_val = obj.text.as_ref()?;

    let content = text_val
        .get("text")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            warnings.push(format!(
                "Object '{}': text object has no 'text' field — using empty string",
                obj_name
            ));
            ""
        })
        .to_string();

    let font_family = text_val
        .get("font")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(|f| format!("{}, sans-serif", f))
        .unwrap_or_else(|| "sans-serif".to_string());

    let font_size = text_val
        .get("fontsize")
        .and_then(|v| v.as_f64())
        .unwrap_or(32.0)
        .max(1.0);

    let color = text_val
        .get("color")
        .and_then(|v| v.as_str())
        .and_then(we_color_to_hex)
        .unwrap_or_else(|| "#ffffff".to_string());

    let align = match text_val.get("align").and_then(|v| v.as_i64()) {
        Some(0) => TextAlign::Left,
        Some(2) => TextAlign::Right,
        _ => TextAlign::Center,
    };

    if let serde_json::Value::Object(vis_obj) = visible_val {
        if let Some(prop_name) = vis_obj.get("user").and_then(|v| v.as_str()) {
            warnings.push(format!(
                "Object '{}' (text): visibility is controlled by property '{}' — \
                 using default state; runtime control requires manual wiring",
                obj_name, prop_name
            ));
        }
    }

    let transform = we_transform_to_mural(&obj.origin, &obj.scale, &obj.angles, canvas_w, canvas_h);

    Some(LayerDef {
        texture_size: None,
        property_scripts: Default::default(),
        property_animations: Default::default(),
        opacity_animation: None,
        opacity_script: None,
        id: layer_id.to_string(),
        name: obj_name.to_string(),
        layer_type: LayerType::Text,
        src: None,
        visible: we_visible(visible_val),
        opacity: alpha.unwrap_or(1.0),
        blend_mode: BlendMode::Normal,
        properties: HashMap::new(),
        loop_video: false,
        fit: VideoFit::Cover,
        muted: false,
        color: None,
        transform,
        parallax: 0.0,
        we_parallax: None,
        inputs: HashMap::new(),
        mask_id: None,
        sprite_sheet: None,
        puppet: None,
        text_config: Some(TextConfig {
            content,
            font_family,
            font_size,
            color,
            align,
            dynamic: false,
        }),
        input_configs: HashMap::new(),
        vertex_src: None,
        particle_config: None,
        passes: vec![],
    })
}

// ── Tests ─────────────────────────────────────────────────────────────────────

/// WE clears the scene to `general.clearcolor` before drawing, so it shows
/// wherever no layer covers (1313812430: particles over purple). Black is the
/// harness's own background, so only another colour needs a layer.
fn clear_color_layer(general: &WeSceneGeneral) -> Option<LayerDef> {
    let v = general.clear_color.get("value").unwrap_or(&general.clear_color);
    let hex = super::shader::we_rgb_to_hex(v.as_str()?)?;
    if hex.eq_ignore_ascii_case("#000000") {
        return None;
    }
    Some(LayerDef {
        texture_size: None,
        property_scripts: Default::default(),
        property_animations: Default::default(),
        opacity_animation: None,
        opacity_script: None,
        id: "clearcolor".into(),
        name: "Clear colour".into(),
        layer_type: LayerType::Color,
        src: None,
        visible: true,
        opacity: 1.0,
        blend_mode: BlendMode::Normal,
        properties: HashMap::new(),
        loop_video: false,
        fit: VideoFit::Stretch,
        muted: true,
        color: Some(hex),
        transform: LayerTransform { origin: [0.5, 0.5], scale: [1.0, 1.0], rotation: 0.0, anchor: [0.5, 0.5] },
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
    })
}

/// Crop an animation atlas that is not a uniform grid to its first frame,
/// drawn still.
fn crop_to_first_frame(path: &Path, (x, y, w, h): (u32, u32, u32, u32), warnings: &mut Vec<String>) {
    let Ok(img) = image::open(path) else { return };
    if x + w > img.width() || y + h > img.height() || (img.width(), img.height()) == (w, h) {
        return;
    }
    if img.crop_imm(x, y, w, h).save(path).is_ok() {
        warnings.push(format!("Animated texture {}: packed atlas, drawn as its first frame", path.display()));
    }
}

/// Crop an extracted animation sheet to its frame grid; None (no animation)
/// if it cannot be read or does not hold the grid.
pub(super) fn crop_to_sprite_grid(
    path: &Path,
    g: &crate::wallpaper::tex::SpriteGrid,
    warnings: &mut Vec<String>,
) -> Option<SpriteSheet> {
    let (w, h) = (g.cols * g.cell_w, g.rows * g.cell_h);
    let img = image::open(path).ok()?;
    if img.width() < w || img.height() < h {
        warnings.push(format!("Animated texture {}: frame grid exceeds the sheet; drawn still", path.display()));
        return None;
    }
    if (img.width(), img.height()) != (w, h) {
        img.crop_imm(0, 0, w, h).save(path).ok()?;
    }
    Some(SpriteSheet { cols: g.cols, rows: g.rows, fps: g.fps, frame_count: g.frames })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_user_properties_coerce_numeric_strings_only() {
        let props: HashMap<String, WeProperty> = serde_json::from_value(serde_json::json!({
            "timeofday": {"type": "combo", "value": "2"},
            "rain": {"type": "bool", "value": true},
            "tint": {"type": "color", "value": "0.5 0.25 1"},
            "speed": {"type": "slider", "value": 0.75},
            "label": {"type": "text"}
        }))
        .unwrap();
        let user = script_user_properties(&props);
        assert_eq!(user.get("timeofday"), Some(&serde_json::json!(2)));
        assert_eq!(user.get("rain"), Some(&serde_json::json!(true)));
        assert_eq!(user.get("tint"), Some(&serde_json::json!("0.5 0.25 1")));
        assert_eq!(user.get("speed"), Some(&serde_json::json!(0.75)));
        assert!(!user.contains_key("label"));
    }

    #[test]
    fn script_layers_are_the_objects_scripts_name() {
        let scene = serde_json::json!({"objects": [
            {"name": "SharedAngle1", "angles": "20 0 100", "visible": {"script": "export function update(v) { thisScene.getLayer(\"SharedAngle1\").angles = new Vec3(1, 2, 3); }", "value": false}},
            {"name": "Unnamed", "origin": "1 2 3"},
            {"name": "Tail", "effects": [{"passes": [{"constantshadervalues": {"point0": {"script": "let a = thisScene.getLayer('SharedOffset1');"}}}]}]},
            {"name": "SharedOffset1", "angles": "0.1 0.2 0", "visible": false}
        ]});
        let layers = script_layer_objects(&scene);
        let names: Vec<&str> = layers.iter().map(|l| l["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["SharedAngle1", "SharedOffset1"]);
        assert_eq!(layers[0]["angles"], serde_json::json!([20.0, 0.0, 100.0]));
        assert_eq!(layers[0]["visible"], false);
        assert!(layers[0]["scripts"]["visible"]
            .as_str()
            .unwrap()
            .contains("angles"));
        assert_eq!(layers[1]["scripts"], serde_json::json!({}));
    }

    fn composite_test_layer(id: &str, visible: bool) -> LayerDef {
        LayerDef {
            texture_size: None,
            id: id.into(),
            name: id.into(),
            layer_type: LayerType::Shader,
            src: Some(format!("{id}.glsl")),
            visible,
            opacity: 1.0,
            blend_mode: BlendMode::Normal,
            properties: HashMap::new(),
            property_scripts: HashMap::new(),
            property_animations: HashMap::new(),
            opacity_animation: None,
            opacity_script: None,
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

    #[test]
    fn child_transforms_are_relative_to_the_parent() {
        let o = |v: serde_json::Value| serde_json::from_value::<WeObject>(v).unwrap();
        let out = resolve_parent_transforms(vec![
            o(serde_json::json!({"id": 1, "origin": "100 200 0", "scale": "2 2 1"})),
            o(serde_json::json!({"id": 2, "parent": 1, "origin": "-10 5 0", "scale": "0.5 1 1"})),
            o(serde_json::json!({"id": 3, "parent": 2, "origin": {"user": "x", "value": "4 0 0"}})),
        ]);
        assert_eq!(out[1].origin, serde_json::json!("80 210 0"));
        assert_eq!(out[1].scale, serde_json::json!("1 2 1"));
        assert_eq!(out[2].origin["value"], serde_json::json!("84 210 0"));
        assert_eq!(out[0].origin, serde_json::json!("100 200 0"));
    }

    #[test]
    fn children_of_a_hidden_parent_are_hidden() {
        let o = |id: u64, parent: Option<u64>, vis: serde_json::Value| {
            let mut v = serde_json::json!({"id": id, "visible": vis});
            if let Some(p) = parent { v["parent"] = p.into(); }
            serde_json::from_value::<WeObject>(v).unwrap()
        };
        let out = hide_children_of_hidden(vec![
            o(1, None, serde_json::json!({"user": "enabled", "value": false})),
            o(2, Some(1), serde_json::Value::Null),
            o(3, Some(2), serde_json::Value::Bool(true)),
            o(4, None, serde_json::Value::Null),
        ]);
        let vis: Vec<bool> = out.iter().map(|o| we_visible(&o.visible)).collect();
        assert_eq!(vis, [false, false, false, true]);
    }

    #[test]
    fn resolves_forward_hidden_effectful_image_composite_locally() {
        assert_eq!(
            image_layer_composite_object_id("_rt_imageLayerComposite_36_a"),
            Some(36)
        );
        assert_eq!(
            image_layer_composite_object_id("_rt_imageLayerComposite_36_b"),
            None
        );

        let mut consumer = composite_test_layer("obj-49-blend", true);
        consumer.inputs.insert(1, image_layer_composite_marker(36));
        let mut base = composite_test_layer("obj-36", false);
        base.transform.scale = [0.25, 0.5];
        let mut effect = composite_test_layer("obj-36-scroll", false);
        effect.inputs.insert(0, "obj-36".into());
        effect.transform.scale = [1.0625, 0.9444444444];
        let mut ordinary_hidden = composite_test_layer("obj-77", false);
        ordinary_hidden.transform.scale = [0.4, 0.4];
        let mut layers = vec![consumer, base, effect, ordinary_hidden];
        let objects = HashMap::from([
            (36, (1, 3, "obj-36-scroll".to_string())),
            (77, (3, 4, "obj-77".to_string())),
        ]);
        let mut warnings = vec![];

        resolve_image_layer_composite_inputs(&mut layers, &objects, &mut warnings);

        assert_eq!(
            layers[0].inputs.get(&1).map(String::as_str),
            Some("obj-36-scroll")
        );
        assert!(
            !layers[1].visible && !layers[2].visible,
            "hidden producer must stay hidden"
        );
        assert_eq!(layers[2].transform.origin, [0.5, 0.5]);
        assert_eq!(
            layers[2].transform.scale,
            [1.0, 1.0],
            "producer output uses local UV space"
        );
        assert_eq!(
            layers[3].transform.scale,
            [0.4, 0.4],
            "ordinary hidden layer is untouched"
        );
    }

    #[test]
    fn invalid_and_self_image_composite_references_are_neutralized() {
        let mut unresolved = composite_test_layer("consumer", true);
        unresolved
            .inputs
            .insert(1, image_layer_composite_marker(999));
        let mut self_ref = composite_test_layer("obj-5", true);
        self_ref.inputs.insert(1, image_layer_composite_marker(5));
        let mut layers = vec![unresolved, self_ref];
        let objects = HashMap::from([(5, (1, 2, "obj-5".to_string()))]);
        let mut warnings = vec![];

        resolve_image_layer_composite_inputs(&mut layers, &objects, &mut warnings);

        assert!(!layers[0].inputs.contains_key(&1));
        assert!(!layers[1].inputs.contains_key(&1));
        assert!(warnings.iter().any(|w| w.contains("unresolved")));
        assert!(warnings.iter().any(|w| w.contains("feed back")));
    }

    #[test]
    fn clear_color_becomes_the_bottom_layer_unless_black() {
        let g: WeSceneGeneral =
            serde_json::from_str(r#"{"clearcolor": "0.576 0.075 0.773"}"#).unwrap();
        let l = clear_color_layer(&g).unwrap();
        assert_eq!(l.layer_type, LayerType::Color);
        assert_eq!(l.color.as_deref(), Some("#9313c5"));
        let black: WeSceneGeneral = serde_json::from_str(r#"{"clearcolor": "0 0 0"}"#).unwrap();
        assert!(clear_color_layer(&black).is_none());
        let bound: WeSceneGeneral =
            serde_json::from_str(r#"{"clearcolor": {"user": "bg", "value": "1 1 1"}}"#).unwrap();
        assert_eq!(clear_color_layer(&bound).unwrap().color.as_deref(), Some("#ffffff"));
    }

    #[test]
    fn camera_paths_are_read_from_their_files() {
        let paths = ["scripts/camera_00.json", "missing.json"];
        let camera = serde_json::json!({"center": "0 0 0", "paths": paths});
        let file = r#"{"paths": [{"duration": 60.0, "transforms": [
            {"center": "10 20 0", "timestamp": 5.0, "zoom": 1.5},
            {"center": "0.688 -85.435 0.000", "eye": "0.688 -85.435 1.000", "timestamp": 0.0, "zoom": 1.0}]}]}"#;
        let mut read = |p: &str| (p == "scripts/camera_00.json").then(|| file.to_string());
        let segs = convert_camera_paths(&camera, &mut read).unwrap();
        assert_eq!(segs.len(), 1);
        assert_eq!(segs[0].duration, 60.0);
        assert_eq!(segs[0].keys[0].center, [0.688, -85.435]);
        assert_eq!(segs[0].keys[1].zoom, 1.5);
        assert!(convert_camera_paths(&serde_json::json!({"center": "0 0 0"}), &mut read).is_none());
        let idle = r#"{"paths": [{"duration": 1.0, "transforms": [{"center": "0 0 0", "timestamp": 0.0, "zoom": 1.0}]}]}"#;
        let mut read_idle = |_: &str| Some(idle.to_string());
        assert!(convert_camera_paths(&camera, &mut read_idle).is_none());
    }

    #[test]
    fn camera_zoom_keeps_static_and_animated_values() {
        let general = |zoom: serde_json::Value| -> super::super::types::WeSceneGeneral {
            serde_json::from_value(serde_json::json!({ "zoom": zoom })).unwrap()
        };
        assert_eq!(
            convert_camera_zoom(Some(&general(serde_json::json!(1.0)))),
            None
        );
        assert_eq!(convert_camera_zoom(None), None);
        let z = convert_camera_zoom(Some(&general(serde_json::json!(1.16)))).unwrap();
        assert_eq!((z.value, z.anim.is_some()), (1.16, false));
        let animated = serde_json::json!({"animation": {"c0": [
            {"frame": 0, "value": 1.58}, {"frame": 60, "value": 1.0}],
            "options": {"fps": 1, "length": 60, "mode": "single"}}, "value": 1.0});
        let z = convert_camera_zoom(Some(&general(animated))).unwrap();
        assert!(z.anim.is_some());
    }

    #[test]
    fn camera_shake_needs_enablement_and_warns_on_roughness() {
        fn shake(general: serde_json::Value, warnings: &mut Vec<String>) -> Option<CameraShake> {
            let scene: WeScene =
                serde_json::from_value(serde_json::json!({"general": general, "objects": []}))
                    .unwrap();
            convert_camera_shake(scene.general.as_ref(), warnings)
        }
        let mut w = Vec::new();
        // Disabled, or zero amplitude: no shake.
        assert_eq!(shake(serde_json::json!({"camerashakeamplitude": 1.0, "camerashakespeed": 1.0}), &mut w), None);
        assert_eq!(
            shake(serde_json::json!({"camerashake": true, "camerashakeamplitude": 0.0, "camerashakespeed": 1.0}), &mut w),
            None
        );
        // 1819732462's authored values, including the {"value": ...} user-property form.
        assert_eq!(
            shake(
                serde_json::json!({"camerashake": {"value": true}, "camerashakeamplitude": 1.0,
                                   "camerashakespeed": 1.03, "camerashakeroughness": 0.0}),
                &mut w
            ),
            Some(CameraShake { amplitude: 1.0, speed: 1.03, roughness: 0.0 })
        );
        assert!(w.is_empty());
        shake(
            serde_json::json!({"camerashake": true, "camerashakeamplitude": 0.5,
                               "camerashakespeed": 1.0, "camerashakeroughness": 0.4}),
            &mut w,
        );
        assert_eq!(w.len(), 1, "non-zero roughness is reported as unmodelled");
    }

    #[test]
    fn legacy_bloom_requires_explicit_sdr_enablement() {
        fn parsed(general: serde_json::Value) -> WeScene {
            serde_json::from_value(serde_json::json!({"general": general, "objects": []})).unwrap()
        }

        assert_eq!(
            convert_legacy_bloom(parsed(serde_json::json!({})).general.as_ref()),
            None
        );
        assert_eq!(
            convert_legacy_bloom(
                parsed(serde_json::json!({
                    "bloom": false, "hdr": false, "bloomstrength": 0.58, "bloomthreshold": 0.24
                }))
                .general
                .as_ref()
            ),
            None
        );
        assert_eq!(
            convert_legacy_bloom(
                parsed(serde_json::json!({
                    "bloom": true, "hdr": true, "bloomstrength": 0.58, "bloomthreshold": 0.24
                }))
                .general
                .as_ref()
            ),
            None
        );
        assert_eq!(
            convert_legacy_bloom(
                parsed(serde_json::json!({
                    "bloom": true, "hdr": false, "bloomstrength": 0.58, "bloomthreshold": 0.24
                }))
                .general
                .as_ref()
            ),
            Some(LegacyBloom {
                strength: 0.58,
                threshold: 0.24
            })
        );
    }

    #[test]
    fn user_bindings_take_the_project_property_value() {
        let props: HashMap<String, WeProperty> = serde_json::from_value(serde_json::json!({
            "coloring": {"type": "color", "value": "0 0.47 1"},
            "reflection": {"type": "combo", "value": "4"},
            "paddles": {"type": "bool", "value": false},
            "strength": {"type": "slider", "value": 0.5},
        }))
        .unwrap();
        let mut scene = serde_json::json!({"objects": [
            {"visible": {"user": {"name": "reflection", "condition": "4"}, "value": false}},
            {"visible": {"user": {"name": "reflection", "condition": "1"}, "value": true}},
            {"visible": {"user": "paddles", "value": true},
             "effects": [{"passes": [{"constantshadervalues": {
                "color": {"user": "coloring", "value": "1 0 0"},
                "alpha": {"user": "strength", "value": 0.25},
                "other": {"user": "missing", "value": 3}}}]}]},
        ]});
        resolve_user_bindings(&mut scene, &props);
        let o = &scene["objects"];
        assert_eq!(o[0]["visible"]["value"], true);
        assert_eq!(o[1]["visible"]["value"], false);
        assert_eq!(o[2]["visible"]["value"], false);
        let c = &o[2]["effects"][0]["passes"][0]["constantshadervalues"];
        assert_eq!(c["color"]["value"], "0 0.47 1");
        assert_eq!(c["alpha"]["value"], 0.5);
        assert_eq!(c["other"]["value"], 3);
        let mut v = serde_json::json!({"user": "strength", "value": "1 1"});
        resolve_user_bindings(&mut v, &props);
        assert_eq!(v["value"], "0.5 0.5");
    }

    #[test]
    fn image_color_tint_is_identity_for_white_and_null() {
        assert_eq!(image_color_tint(&serde_json::json!("1 1 1")), None);
        let bound = serde_json::json!({"user": "floor1", "value": "1 0 0"});
        assert_eq!(image_color_tint(&bound).as_deref(), Some("#ff0000"));
        assert_eq!(image_color_tint(&serde_json::json!("1.00000 1.00000 1.00000")), None);
        assert_eq!(image_color_tint(&serde_json::Value::Null), None);
        assert_eq!(
            image_color_tint(&serde_json::json!("1 0.4549 0.4549")),
            Some("#ff7474".to_string())
        );
    }

    #[test]
    fn effectless_composition_layer_is_kept_only_when_sampled() {
        assert!(backdrop_is_needed(false, true));
        assert!(backdrop_is_needed(true, false));
        assert!(!backdrop_is_needed(false, false));
    }

    #[test]
    fn full_composition_project_layer_is_a_backdrop() {
        assert!(is_backdrop_model("models/util/projectlayer.json"));
        assert!(is_backdrop_model("models/util/composelayer.json"));
        assert!(is_backdrop_model("models/util/fullscreenlayer.json"));
        assert!(!is_backdrop_model("models/util/solidlayer.json"));
        assert!(!is_backdrop_model("models/valor1.json"));
    }

    #[test]
    fn solid_copybackground_composite_context_is_not_drawn() {
        use crate::wallpaper::we::types::WeEffect;
        let base = |cb: serde_json::Value, effects: Option<Vec<WeEffect>>| WeObject {
            id: Some(193),
            name: Some("Solid".into()),
            image: Some("models/util/solidlayer.json".into()),
            visible: serde_json::Value::Bool(true),
            alpha: Default::default(),
            color: serde_json::Value::Null,
            color_blend_mode: serde_json::Value::Null,
            origin: serde_json::Value::Null,
            scale: serde_json::Value::Null,
            angles: serde_json::Value::Null,
            size: serde_json::Value::Null,
            alignment: serde_json::Value::Null,
            parent: None,
            parallax_depth: serde_json::Value::Null,
            copybackground: cb,
            effects,
            text: None,
            particle: None,
            animationlayers: vec![],
            sound: None,
            light: None,
            shape: None,
            model: None,
            instanceoverride: serde_json::Value::Null,
        };
        let visible_effect = || {
            vec![WeEffect {
                name: None,
                file: Some("effects/opacity/effect.json".into()),
                visible: serde_json::Value::Bool(true),
                passes: None,
            }]
        };
        // Solid + copybackground + visible effect: composite context, hidden.
        assert!(solid_composite_context(&base(
            serde_json::Value::Bool(true),
            Some(visible_effect())
        )));
        // Solid without effects still draws (plain colour fill).
        assert!(!solid_composite_context(&base(
            serde_json::Value::Bool(true),
            None
        )));
        // Solid without copybackground draws normally even with an effect.
        assert!(!solid_composite_context(&base(
            serde_json::Value::Bool(false),
            Some(visible_effect())
        )));
        // Property-wrapped copybackground true is honoured.
        assert!(solid_composite_context(&base(
            serde_json::json!({"value": true}),
            Some(visible_effect())
        )));
        // Invisible effects do not turn the solid into a composite context.
        let mut hidden = visible_effect();
        hidden[0].visible = serde_json::Value::Bool(false);
        assert!(!solid_composite_context(&base(
            serde_json::Value::Bool(true),
            Some(hidden)
        )));
    }

    #[test]
    fn converts_wrapped_we_parallax_without_collapsing_axes() {
        let scene: WeScene = serde_json::from_value(serde_json::json!({
            "general": {
                "orthogonalprojection": {"width": 3840, "height": 2160},
                "cameraparallax": {"value": true},
                "cameraparallaxamount": {"value": "0.03"},
                "cameraparallaxmouseinfluence": 0.75,
                "cameraparallaxdelay": {"value": 2}
            },
            "objects": []
        }))
        .unwrap();
        let p = convert_we_parallax(
            scene.general.as_ref(),
            &serde_json::json!({"value": "1.58 0.5"}),
        )
        .unwrap();
        assert!(p.enabled);
        assert_eq!(p.depth, [1.58, 0.5]);
        assert!((p.amount - 0.03).abs() < 1e-12);
        assert!((p.influence - 0.75).abs() < 1e-12);
        assert_eq!(p.delay, 2.0);
        assert!(convert_we_parallax(scene.general.as_ref(), &serde_json::Value::Null).is_none());
    }

    #[test]
    fn zero_sized_solid_layers_are_detected() {
        assert!(has_zero_size(&serde_json::json!("0.00000 0.00000")));
        assert!(has_zero_size(&serde_json::json!({"value": "100 0"})));
        assert!(!has_zero_size(&serde_json::json!("70 100")));
        assert!(!has_zero_size(&serde_json::Value::Null));
    }

    #[test]
    fn workshop_models_marked_solidlayer_are_solid() {
        let pkg_bytes = crate::wallpaper::pkg::tests::build_pkg(&[
            (
                "models/workshop/1/solid_instance_model.json",
                br#"{"instanced":true,"material":"materials/util/solidlayer_instance_4.json","solidlayer":true}"#,
            ),
            ("models/tree.json", br#"{"material":"materials/tree.json"}"#),
        ]);
        let dir = std::env::temp_dir().join(format!("mural-solid-model-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pkg_path = dir.join("scene.pkg");
        std::fs::write(&pkg_path, pkg_bytes).unwrap();
        let mut pkg = PkgArchive::open(&pkg_path).unwrap();
        assert!(model_is_solid(&mut pkg, &dir, "models/workshop/1/solid_instance_model.json"));
        assert!(!model_is_solid(&mut pkg, &dir, "models/tree.json"));
        assert!(!model_is_solid(&mut pkg, &dir, "models/missing.json"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn image_texture_name_with_dots_is_a_tex() {
        // "wallpapersden.com_the-lonely-tree" has no real extension: it is an
        // implicit .tex, not an unsupported ".com_the-lonely-tree" format.
        let texv = crate::wallpaper::tex::tests::build_texv(9, 1, 1, 0xFFFF_FFFF, 0, 0, &[200]);
        let pkg_bytes = crate::wallpaper::pkg::tests::build_pkg(&[
            ("models/tree.json", br#"{"material":"materials/tree.json"}"#),
            (
                "materials/tree.json",
                br#"{"passes":[{"textures":["site.com_tree"]}]}"#,
            ),
            ("materials/site.com_tree.tex", &texv),
        ]);
        let dir = std::env::temp_dir().join(format!("mural-dotted-tex-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pkg_path = dir.join("scene.pkg");
        std::fs::write(&pkg_path, pkg_bytes).unwrap();
        let mut pkg = PkgArchive::open(&pkg_path).unwrap();
        let mut w = vec![];
        let out =
            extract_image_layer(&mut pkg, &dir, &dir, "models/tree.json", "obj-1", &mut w).unwrap();
        assert_eq!(out.as_deref(), Some("obj-1-site.com_tree.png"), "{w:?}");
        let _ = std::fs::remove_dir_all(dir);
    }
    use super::super::types::WeObject;
    use crate::wallpaper::pkg::PkgArchive;

    fn make_text_obj(text_val: serde_json::Value) -> WeObject {
        WeObject {
            id: Some(99),
            name: Some("Label".into()),
            image: None,
            visible: serde_json::Value::Bool(true),
            alpha: crate::wallpaper::we::types::WeScalar::fixed(0.9),
            color: serde_json::Value::Null,
            color_blend_mode: serde_json::Value::Null,
            origin: serde_json::json!("960.0 540.0 0.0"),
            scale: serde_json::Value::Null,
            angles: serde_json::Value::Null,
            size: serde_json::Value::Null,
            alignment: serde_json::Value::Null,
            parent: None,
            parallax_depth: serde_json::Value::Null,
            copybackground: serde_json::Value::Null,
            effects: None,
            animationlayers: vec![],
            text: Some(text_val),
            particle: None,
            sound: None,
            light: None,
            shape: None,
            model: None,
            instanceoverride: serde_json::Value::Null,
        }
    }

    #[test]
    fn test_convert_text_object_basic() {
        let obj = make_text_obj(serde_json::json!({
            "text": "Hello World",
            "font": "Arial",
            "fontsize": 48,
            "color": "1 0 0",
            "align": 2
        }));
        let mut warnings = Vec::new();
        let layer = convert_text_object(
            &obj,
            "obj-99",
            "Label",
            &obj.visible,
            obj.alpha.value,
            1920.0,
            1080.0,
            &mut warnings,
        )
        .expect("should produce a layer");
        assert_eq!(layer.layer_type, LayerType::Text);
        assert_eq!(layer.opacity, 0.9);
        assert!(layer.visible);
        let tc = layer.text_config.unwrap();
        assert_eq!(tc.content, "Hello World");
        assert_eq!(tc.font_family, "Arial, sans-serif");
        assert!((tc.font_size - 48.0).abs() < 1e-6);
        assert_eq!(tc.color, "#ff0000");
        assert_eq!(tc.align, TextAlign::Right);
        assert!(!tc.dynamic);
        assert!(warnings.is_empty());
    }

    #[test]
    fn test_convert_text_object_defaults() {
        let obj = make_text_obj(serde_json::json!({ "text": "Hi" }));
        let mut warnings = Vec::new();
        let layer = convert_text_object(
            &obj,
            "obj-99",
            "Label",
            &obj.visible,
            None,
            1920.0,
            1080.0,
            &mut warnings,
        )
        .unwrap();
        let tc = layer.text_config.unwrap();
        assert_eq!(tc.font_family, "sans-serif");
        assert!((tc.font_size - 32.0).abs() < 1e-6);
        assert_eq!(tc.color, "#ffffff");
        assert_eq!(tc.align, TextAlign::Center);
    }

    #[test]
    fn test_convert_text_object_prop_visibility_warns() {
        let mut obj = make_text_obj(serde_json::json!({ "text": "Cond" }));
        obj.visible = serde_json::json!({"user": "showLabel", "value": false});
        let mut warnings = Vec::new();
        let layer = convert_text_object(
            &obj,
            "obj-99",
            "Label",
            &obj.visible,
            None,
            1920.0,
            1080.0,
            &mut warnings,
        )
        .unwrap();
        assert!(!layer.visible); // default state from "value": false
        assert!(warnings.iter().any(|w| w.contains("showLabel")));
    }

    #[test]
    fn test_extract_sound_files_from_fs() {
        let tmp = std::env::temp_dir().join("mural_test_sound_extract_we");
        std::fs::create_dir_all(&tmp).unwrap();
        let src_audio = tmp.join("ambient.ogg");
        std::fs::write(&src_audio, b"fake ogg").unwrap();

        // Build a minimal empty pkg
        let pkg_bytes = {
            let ver = b"PKGV0013\0";
            let mut v = Vec::new();
            v.extend_from_slice(&(ver.len() as u32).to_le_bytes());
            v.extend_from_slice(ver);
            v.extend_from_slice(&0u32.to_le_bytes());
            v
        };
        let pkg_file = tmp.join("scene_snd.pkg");
        std::fs::write(&pkg_file, &pkg_bytes).unwrap();
        let mut pkg = PkgArchive::open(&pkg_file).unwrap();

        let sound_val = serde_json::json!([{"filename": "ambient.ogg", "loop": true}]);
        let dest = tmp.join("dest_sound_we");
        std::fs::create_dir_all(&dest).unwrap();
        let mut warnings = Vec::new();
        let copied = extract_sound_files(&sound_val, &mut pkg, &tmp, &dest, &mut warnings);
        assert_eq!(copied, vec!["ambient.ogg"]);
        assert!(dest.join("ambient.ogg").exists());
        assert!(warnings.is_empty());
    }

    #[test]
    fn test_extract_sound_files_missing() {
        let tmp = std::env::temp_dir().join("mural_test_sound_missing_we");
        std::fs::create_dir_all(&tmp).unwrap();
        let pkg_bytes = {
            let ver = b"PKGV0013\0";
            let mut v = Vec::new();
            v.extend_from_slice(&(ver.len() as u32).to_le_bytes());
            v.extend_from_slice(ver);
            v.extend_from_slice(&0u32.to_le_bytes());
            v
        };
        let pkg_file = tmp.join("scene2_we.pkg");
        std::fs::write(&pkg_file, &pkg_bytes).unwrap();
        let mut pkg = PkgArchive::open(&pkg_file).unwrap();

        let sound_val = serde_json::json!([{"filename": "nonexistent.mp3"}]);
        let dest = tmp.join("dest_sound2_we");
        std::fs::create_dir_all(&dest).unwrap();
        let mut warnings = Vec::new();
        let copied = extract_sound_files(&sound_val, &mut pkg, &tmp, &dest, &mut warnings);
        assert!(copied.is_empty());
        assert!(warnings.iter().any(|w| w.contains("nonexistent.mp3")));
    }

    #[test]
    fn test_classify_we_object_image() {
        let obj = WeObject {
            id: Some(1),
            name: Some("bg".into()),
            image: Some("models/bg.json".into()),
            visible: serde_json::Value::Null,
            alpha: Default::default(),
            color: serde_json::Value::Null,
            color_blend_mode: serde_json::Value::Null,
            origin: serde_json::Value::Null,
            scale: serde_json::Value::Null,
            angles: serde_json::Value::Null,
            size: serde_json::Value::Null,
            alignment: serde_json::Value::Null,
            parent: None,
            parallax_depth: serde_json::Value::Null,
            copybackground: serde_json::Value::Null,
            effects: None,
            animationlayers: vec![],
            text: None,
            particle: None,
            sound: None,
            light: None,
            shape: None,
            model: None,
            instanceoverride: serde_json::Value::Null,
        };
        assert_eq!(classify_we_object(&obj), WeObjectType::Image);
    }

    #[test]
    fn test_classify_we_object_sound() {
        let obj = WeObject {
            id: Some(2),
            name: Some("rain".into()),
            image: None,
            visible: serde_json::Value::Null,
            alpha: Default::default(),
            color: serde_json::Value::Null,
            color_blend_mode: serde_json::Value::Null,
            origin: serde_json::Value::Null,
            scale: serde_json::Value::Null,
            angles: serde_json::Value::Null,
            size: serde_json::Value::Null,
            alignment: serde_json::Value::Null,
            parent: None,
            parallax_depth: serde_json::Value::Null,
            copybackground: serde_json::Value::Null,
            effects: None,
            animationlayers: vec![],
            text: None,
            particle: None,
            sound: Some(serde_json::json!({})),
            light: None,
            shape: None,
            model: None,
            instanceoverride: serde_json::Value::Null,
        };
        assert_eq!(classify_we_object(&obj), WeObjectType::Sound);
    }

    #[test]
    fn test_classify_we_object_particle() {
        let obj = WeObject {
            id: Some(3),
            name: Some("sparks".into()),
            image: None,
            visible: serde_json::Value::Null,
            alpha: Default::default(),
            color: serde_json::Value::Null,
            color_blend_mode: serde_json::Value::Null,
            origin: serde_json::Value::Null,
            scale: serde_json::Value::Null,
            angles: serde_json::Value::Null,
            size: serde_json::Value::Null,
            alignment: serde_json::Value::Null,
            parent: None,
            parallax_depth: serde_json::Value::Null,
            copybackground: serde_json::Value::Null,
            effects: None,
            animationlayers: vec![],
            text: None,
            particle: Some(serde_json::json!({})),
            sound: None,
            light: None,
            shape: None,
            model: None,
            instanceoverride: serde_json::Value::Null,
        };
        assert_eq!(classify_we_object(&obj), WeObjectType::Particle);
    }
}
