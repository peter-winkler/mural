//! Wallpaper Engine data types used during conversion.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Extract an f64 from a WE scalar field that may be either a plain number, a
/// property-bound map `{"user": "<prop>", "value": <number>}`, or a numeric
/// string. Returns `None` for any other shape (null, absent, etc.).
pub fn we_value_to_f64(v: &serde_json::Value) -> Option<f64> {
    match v {
        serde_json::Value::Number(n) => n.as_f64(),
        serde_json::Value::Object(m) => m.get("value").and_then(we_value_to_f64),
        serde_json::Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

/// Extract a bool from a plain WE field or recursively from its property-bound
/// `{ "value": ... }` wrapper.
pub fn we_value_to_bool(v: &serde_json::Value) -> Option<bool> {
    match v {
        serde_json::Value::Bool(b) => Some(*b),
        serde_json::Value::Object(m) => m.get("value").and_then(we_value_to_bool),
        serde_json::Value::Number(n) => n.as_i64().map(|n| n != 0),
        serde_json::Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
            "true" | "1" => Some(true),
            "false" | "0" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

/// A WE scalar that may be fixed, property-bound (`{"user", "value"}`) or a
/// timeline animation (`{"animation", "value"}`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WeScalar {
    /// The fixed, bound-default or animation-start value.
    pub value: Option<f64>,
    pub animation: Option<crate::wallpaper::manifest::KeyframeTrack>,
    /// A SceneScript module (`{"script", "value"}`) whose `update(value)`
    /// returns the value each frame.
    pub script: Option<String>,
}

impl WeScalar {
    pub fn fixed(v: f64) -> Self {
        WeScalar {
            value: Some(v),
            animation: None,
            script: None,
        }
    }
}

impl<'de> Deserialize<'de> for WeScalar {
    fn deserialize<D: serde::Deserializer<'de>>(de: D) -> Result<Self, D::Error> {
        let v = serde_json::Value::deserialize(de)?;
        Ok(WeScalar {
            value: we_value_to_f64(&v),
            animation: super::animation::parse_we_animation(&v).filter(|t| t.channels.len() == 1),
            script: v.get("script").and_then(|s| s.as_str()).map(str::to_string),
        })
    }
}

/// The result of a successful WE→Mural conversion.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConversionResult {
    /// Absolute path to the newly-created Mural wallpaper directory.
    pub path: String,
    /// Non-fatal warnings (skipped assets, unsupported features, etc.).
    pub warnings: Vec<String>,
}

// ── WE data structures ────────────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
pub struct WeProject {
    #[serde(rename = "type")]
    pub wallpaper_type: String,
    pub file: Option<String>,
    pub title: Option<String>,
    pub description: Option<String>,
    pub preview: Option<String>,
    pub tags: Option<Vec<String>>,
    pub general: Option<WeGeneral>,
}

#[derive(Debug, Deserialize)]
pub struct WeGeneral {
    #[serde(default, rename = "supportsaudioprocessing")]
    pub supports_audio_processing: bool,
    pub properties: Option<HashMap<String, WeProperty>>,
    #[serde(rename = "orthogonalprojection")]
    pub orthogonal_projection: Option<WeProjection>,
}

#[derive(Debug, Deserialize, Clone)]
pub struct WeProjection {
    // Auto projections may carry `"width": null` (1124741739).
    #[serde(default = "default_1920", deserialize_with = "null_as_1920")]
    pub width: f64,
    #[serde(default = "default_1080", deserialize_with = "null_as_1080")]
    pub height: f64,
    pub auto: Option<bool>,
}

fn default_1920() -> f64 {
    1920.0
}
fn default_1080() -> f64 {
    1080.0
}
fn null_as_1920<'de, D: serde::Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    Ok(lenient_f64(d)?.unwrap_or(1920.0))
}
fn null_as_1080<'de, D: serde::Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    Ok(lenient_f64(d)?.unwrap_or(1080.0))
}

/// A number that the editor may also have written as a numeric string
/// (`"max": "100"` in 1131881382) or as null.
fn lenient_f64<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    use serde::de::Error;
    match Option::<serde_json::Value>::deserialize(d)? {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(serde_json::Value::Number(n)) => Ok(n.as_f64()),
        Some(serde_json::Value::String(s)) => s
            .trim()
            .parse()
            .map(Some)
            .map_err(|_| D::Error::custom(format!("expected a number, got {s:?}"))),
        Some(v) => Err(D::Error::custom(format!("expected a number, got {v}"))),
    }
}

#[derive(Debug, Deserialize, Clone)]
pub struct WeProperty {
    #[serde(rename = "type")]
    pub prop_type: Option<String>,
    pub text: Option<String>,
    pub value: Option<serde_json::Value>,
    #[serde(default, deserialize_with = "lenient_f64")]
    pub min: Option<f64>,
    #[serde(default, deserialize_with = "lenient_f64")]
    pub max: Option<f64>,
    #[serde(default, deserialize_with = "lenient_f64")]
    pub step: Option<f64>,
    pub options: Option<Vec<WeComboOption>>,
}

#[derive(Debug, Deserialize, Clone)]
pub struct WeComboOption {
    pub label: Option<String>,
    pub value: Option<serde_json::Value>,
}

#[derive(Debug, Deserialize)]
pub struct WeScene {
    pub objects: Option<Vec<WeObject>>,
    pub general: Option<WeSceneGeneral>,
    /// The scene camera (`center`, `eye`, `paths`, ...), kept raw.
    #[serde(default)]
    pub camera: serde_json::Value,
}

#[derive(Debug, Deserialize)]
pub struct WeSceneGeneral {
    #[serde(rename = "orthogonalprojection")]
    pub orthogonal_projection: Option<WeProjection>,
    /// The colour WE clears the scene to before drawing ("r g b", 0-1).
    #[serde(default, rename = "clearcolor")]
    pub clear_color: serde_json::Value,
    #[serde(default)]
    pub bloom: serde_json::Value,
    #[serde(default, rename = "bloomstrength")]
    pub bloom_strength: serde_json::Value,
    #[serde(default, rename = "bloomthreshold")]
    pub bloom_threshold: serde_json::Value,
    #[serde(default)]
    pub hdr: serde_json::Value,
    #[serde(default, rename = "cameraparallax")]
    pub camera_parallax: serde_json::Value,
    #[serde(default, rename = "cameraparallaxamount")]
    pub camera_parallax_amount: serde_json::Value,
    #[serde(default, rename = "cameraparallaxmouseinfluence")]
    pub camera_parallax_mouse_influence: serde_json::Value,
    #[serde(default, rename = "cameraparallaxdelay")]
    pub camera_parallax_delay: serde_json::Value,
    #[serde(default, rename = "camerashake")]
    pub camera_shake: serde_json::Value,
    #[serde(default, rename = "camerashakeamplitude")]
    pub camera_shake_amplitude: serde_json::Value,
    #[serde(default, rename = "camerashakespeed")]
    pub camera_shake_speed: serde_json::Value,
    #[serde(default, rename = "camerashakeroughness")]
    pub camera_shake_roughness: serde_json::Value,
    /// Orthographic camera zoom: the view spans the scene size / zoom.
    #[serde(default)]
    pub zoom: serde_json::Value,
}

/// One entry of an object's `animationlayers`: a puppet animation playing.
#[derive(Debug, Deserialize, Clone, Default)]
pub struct WeAnimationLayer {
    pub animation: Option<u64>,
    /// Fixed, or scripted/property-bound (`{"value": ..}`).
    #[serde(default)]
    pub rate: WeScalar,
    #[serde(default)]
    pub blend: WeScalar,
    pub additive: Option<bool>,
    /// Usually a bool; `{"user": .., "value": bool}` for a property-bound one.
    #[serde(default)]
    pub visible: serde_json::Value,
}

#[derive(Debug, Deserialize, Clone)]
pub struct WeObject {
    pub id: Option<u64>,
    pub name: Option<String>,
    pub image: Option<String>,
    // `visible` is normally a bool, but WE also uses `{"user": "<prop>", "value": <bool>}`
    // when visibility is controlled by a user property.
    #[serde(default = "serde_json::Value::default")]
    pub visible: serde_json::Value,
    // `alpha` is normally a number, but WE also property-binds it as
    // `{"user": "<prop>", "value": <number>}` or animates it — accept any form.
    #[serde(default)]
    pub alpha: WeScalar,
    /// Object colour, "r g b" in 0–1 (solid layers fill with it).
    #[serde(default)]
    pub color: serde_json::Value,
    /// How the finished layer composites onto the scene, in the shader
    /// `BLENDMODE` numbering (7 = Screen, 9 = Add); 0 or absent is normal.
    #[serde(default, rename = "colorBlendMode")]
    pub color_blend_mode: serde_json::Value,
    // WE stores these as space-separated strings: "x y z"
    // They may also be absent (separators, sound-only objects, etc.)
    #[serde(default)]
    pub origin: serde_json::Value,
    #[serde(default)]
    pub scale: serde_json::Value,
    #[serde(default)]
    pub angles: serde_json::Value,
    /// Pixel size of an image object ("w h"); drawn `size × scale` large.
    #[serde(default)]
    pub size: serde_json::Value,
    /// Which edge or corner of the object sits at `origin` ("bottom",
    /// "topleft", ...; absent or "center" = its centre).
    #[serde(default)]
    pub alignment: serde_json::Value,
    /// Id of the parent object; a hidden parent hides its children.
    #[serde(default)]
    pub parent: Option<u64>,
    /// Per-axis Wallpaper Engine camera parallax depth (usually "x y").
    #[serde(default, rename = "parallaxDepth")]
    pub parallax_depth: serde_json::Value,
    /// `copybackground` layers sample the scene behind them; a solid layer that
    /// also carries effects provides that composite context without drawing
    /// itself. Accept any form (plain bool or `{value: bool}`) for safety.
    #[serde(default)]
    pub copybackground: serde_json::Value,
    pub effects: Option<Vec<WeEffect>>,
    /// Puppet-warp animations playing on this object's mesh, in order.
    #[serde(default)]
    pub animationlayers: Vec<WeAnimationLayer>,
    pub text: Option<serde_json::Value>,
    pub particle: Option<serde_json::Value>,
    pub sound: Option<serde_json::Value>,
    /// A light source (lights only 3D-lit materials; not modelled).
    #[serde(default)]
    pub light: Option<serde_json::Value>,
    /// A procedural shape (e.g. the quad behind light shafts; not modelled).
    #[serde(default)]
    pub shape: Option<serde_json::Value>,
    /// A 3D model (not modelled).
    #[serde(default)]
    pub model: Option<serde_json::Value>,
    /// Per-instance overrides for particle systems: multipliers for count/size/speed/alpha/lifetime
    /// and optional colorn (RGB 0-1) color override.
    #[serde(default)]
    pub instanceoverride: serde_json::Value,
}

#[derive(Debug, Deserialize, Clone)]
pub struct WeEffect {
    pub name: Option<String>,
    pub file: Option<String>,
    // Same dual-form as WeObject.visible
    #[serde(default)]
    pub visible: serde_json::Value,
    pub passes: Option<Vec<WeEffectPass>>,
}

#[derive(Debug, Deserialize, Clone)]
pub struct WeEffectPass {
    pub shader: Option<String>,
    #[serde(default)]
    pub textures: Vec<serde_json::Value>,
    /// Material property overrides from the scene (material_key → value).
    #[serde(default, rename = "constantshadervalues")]
    pub const_shader_values: HashMap<String, serde_json::Value>,
    /// Explicit combo overrides from the scene (combo_name → value).
    #[serde(default)]
    pub combos: HashMap<String, i64>,
}

/// Minimal view of a WE effect.json file (separate file, inside .pkg).
#[derive(Debug, Deserialize)]
pub struct WeEffectFile {
    pub passes: Vec<WeEffectFilePass>,
    /// The effect's own render targets; `scale` divides the layer size.
    #[serde(default)]
    pub fbos: Vec<WeEffectFbo>,
}

#[derive(Debug, Deserialize)]
pub struct WeEffectFbo {
    pub name: String,
    #[serde(default)]
    pub scale: Option<f64>,
}

#[derive(Debug, Deserialize)]
pub struct WeEffectFilePass {
    pub material: Option<String>,
    /// Optional command for non-material passes (e.g. "copy", "swap").
    #[serde(default)]
    pub command: Option<String>,
    /// Which render targets the pass samples, by texture slot. `previous` is
    /// the effect chain's input (the layer as built so far).
    #[serde(default)]
    pub bind: Vec<WeEffectBind>,
    /// The effect-owned render target this pass writes (`_rt_GlitterTiles`).
    #[serde(default)]
    pub target: Option<String>,
    /// The buffer a `copy` command reads.
    #[serde(default)]
    pub source: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct WeEffectBind {
    pub name: String,
    pub index: u8,
}

/// Minimal view of a WE material.json file (inside .pkg).
#[derive(Debug, Deserialize)]
pub struct WeMaterialFile {
    pub passes: Vec<WeMaterialFilePass>,
}

#[derive(Debug, Deserialize)]
pub struct WeMaterialFilePass {
    pub shader: Option<String>,
    #[serde(default)]
    pub textures: Vec<serde_json::Value>,
}

/// WE object classification.
#[derive(Debug, PartialEq)]
pub enum WeObjectType {
    Image,
    Sound,
    Particle,
    Text,
    Unknown,
}

/// Classify a WE object by its content type.
pub fn classify_we_object(obj: &WeObject) -> WeObjectType {
    if obj.sound.is_some() {
        return WeObjectType::Sound;
    }
    if obj.particle.is_some() {
        return WeObjectType::Particle;
    }
    if obj.text.is_some() {
        return WeObjectType::Text;
    }
    if obj.image.is_some() {
        return WeObjectType::Image;
    }
    WeObjectType::Unknown
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scalar_keeps_its_scenescript() {
        let a: WeScalar = serde_json::from_str(
            r#"{"script":"export function update(v) { return v; }","value":1.0}"#,
        )
        .unwrap();
        assert_eq!(a.value, Some(1.0));
        assert_eq!(
            a.script.as_deref(),
            Some("export function update(v) { return v; }")
        );
        let b: WeScalar = serde_json::from_str("0.5").unwrap();
        assert_eq!((b.value, b.script), (Some(0.5), None));
    }

    #[test]
    fn editor_quirks_in_numbers_parse() {
        let p: WeProjection =
            serde_json::from_str(r#"{"auto":true,"width":null,"height":null}"#).unwrap();
        assert_eq!((p.width, p.height), (1920.0, 1080.0));
        let p: WeProjection = serde_json::from_str(r#"{"width":2560,"height":1440}"#).unwrap();
        assert_eq!((p.width, p.height), (2560.0, 1440.0));
        let w: WeProperty =
            serde_json::from_str(r#"{"type":"slider","min":-100,"max":"100","step":null}"#).unwrap();
        assert_eq!((w.min, w.max, w.step), (Some(-100.0), Some(100.0), None));
        assert!(serde_json::from_str::<WeProperty>(r#"{"max":"lots"}"#).is_err());
    }

    #[test]
    fn effect_pass_bindings_parse() {
        let f: WeEffectFile = serde_json::from_str(
            r#"{"passes":[{"material":"a.json","target":"_rt_Q1","bind":[{"name":"previous","index":0}]},
                         {"material":"b.json","bind":[{"name":"_rt_Q1","index":0},{"name":"previous","index":2}]},
                         {"material":"c.json"}]}"#,
        )
        .unwrap();
        assert_eq!(f.passes[1].bind[1].name, "previous");
        assert_eq!(f.passes[1].bind[1].index, 2);
        assert!(f.passes[2].bind.is_empty());
    }
}
