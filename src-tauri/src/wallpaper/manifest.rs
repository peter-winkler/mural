use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The type of a Mural native wallpaper.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum WallpaperType {
    Web,
    Shader,
    Video,
    /// Multi-layer composited wallpaper rendered via scene_harness.
    Scene,
}

/// Blend mode for a scene layer.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "snake_case")]
pub enum BlendMode {
    #[default]
    Normal,
    Add,
    Multiply,
    Screen,
    Overlay,
    SoftLight,
    HardLight,
    Difference,
    Exclusion,
    ColorDodge,
    ColorBurn,
    Lighten,
    Darken,
    // Extended blend modes (Phase 3b)
    Subtract,
    VividLight,
    LinearLight,
    PinLight,
    Hue,
    Saturation,
    Color,
    Luminosity,
}

/// Texture wrap mode for an iChannel input.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "snake_case")]
pub enum TextureWrap {
    /// Tiles the texture beyond [0, 1]. Default WE behaviour.
    #[default]
    Repeat,
    /// Clamps UV coordinates to the edge of the texture.
    ClampToEdge,
    /// Mirrors the texture at each integer UV boundary.
    MirroredRepeat,
}

/// Texture filter mode for an iChannel input.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "snake_case")]
pub enum TextureFilter {
    /// Bilinear filtering (smooth). Default.
    #[default]
    Linear,
    /// Nearest-neighbour filtering (sharp / pixel-art).
    Nearest,
}

/// Per-input texture configuration for shader layer iChannel inputs.
///
/// Controls how the sampled texture is wrapped and filtered when bound to an
/// iChannel slot. Defaults match the WebGL and WE defaults (linear / repeat).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InputConfig {
    /// UV wrap mode. Default: `repeat`.
    #[serde(default)]
    pub wrap: TextureWrap,
    /// Texture filter mode. Default: `linear`.
    #[serde(default)]
    pub filter: TextureFilter,
}

/// Spatial transform applied to a scene layer.
///
/// All coordinates are in normalised screen space [0, 1].  The identity
/// transform (`LayerTransform::default()`) renders the layer as a fullscreen
/// quad — identical to the behaviour before transforms were added, so existing
/// `mural.json` files that omit the field continue to work.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LayerTransform {
    /// Screen-space centre of the layer, [0, 1] → bottom-left to top-right.
    /// Default: [0.5, 0.5] (centre of screen).
    #[serde(default = "default_center")]
    pub origin: [f64; 2],
    /// Scale relative to fullscreen.  [1.0, 1.0] = fullscreen, [0.5, 0.5] = quarter area.
    #[serde(default = "default_scale")]
    pub scale: [f64; 2],
    /// Rotation in degrees, counter-clockwise (as the scene harness applies it).
    /// Default: 0.
    #[serde(default)]
    pub rotation: f64,
    /// Pivot point within the layer's own quad, [0, 1].  Default: [0.5, 0.5] (centre).
    #[serde(default = "default_center")]
    pub anchor: [f64; 2],
}

impl Default for LayerTransform {
    fn default() -> Self {
        Self {
            origin: [0.5, 0.5],
            scale: [1.0, 1.0],
            rotation: 0.0,
            anchor: [0.5, 0.5],
        }
    }
}

fn default_center() -> [f64; 2] {
    [0.5, 0.5]
}
fn default_scale() -> [f64; 2] {
    [1.0, 1.0]
}

/// Sprite sheet animation settings for image layers.
///
/// Divides the source image into a grid of frames and advances through them at
/// `fps` frames per second. If `frame_count` is 0, all `cols × rows` cells are used.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpriteSheet {
    /// Number of columns in the grid.
    pub cols: u32,
    /// Number of rows in the grid.
    pub rows: u32,
    /// Playback speed in frames per second.
    pub fps: f64,
    /// Total number of frames to cycle through (0 = cols × rows).
    #[serde(default)]
    pub frame_count: u32,
}

/// Puppet warp (image layers only): the image is an atlas of parts that a
/// skinned mesh in `src` (a JSON file beside the manifest, written by the
/// WE converter) puts in place and animates.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PuppetConfig {
    /// The mesh, skeleton and animations, relative to the wallpaper directory.
    pub src: String,
    /// Picture size (pixels) the mesh positions are relative to.
    pub size: [f64; 2],
    /// Animations playing, applied in order over the rest pose.
    #[serde(default)]
    pub layers: Vec<PuppetLayer>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PuppetLayer {
    /// Animation id in the puppet file.
    pub animation: u32,
    #[serde(default = "one")]
    pub rate: f64,
    #[serde(default = "one")]
    pub blend: f64,
    /// Add this animation's change from the rest pose instead of replacing.
    #[serde(default)]
    pub additive: bool,
}

fn one() -> f64 {
    1.0
}

/// The content type of a scene layer.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum LayerType {
    Shader,
    Video,
    Image,
    Color,
    Text,
    Particle,
    /// The composited layers beneath this one, within its transform's
    /// rectangle, stretched to fill the layer: the input of the layers that
    /// consume it (`inputs`), like an adjustment layer. Not drawn itself.
    Backdrop,
}

/// Color stop for particle gradient.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ColorStop {
    /// Position in [0, 1].
    pub t: f64,
    /// CSS hex color.
    pub color: String,
    /// Alpha in [0, 1].
    pub alpha: f64,
}

/// Particle system configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParticleConfig {
    /// Maximum number of live particles.
    pub count: u32,
    /// Lifetime range in seconds [min, max].
    pub lifetime: [f64; 2],
    /// Sprite texture path (relative to wallpaper dir), or None for SDF circle.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sprite: Option<String>,
    /// Gravity in normalized units/sec² [x, y].
    #[serde(default)]
    pub gravity: [f64; 2],
    /// Speed range [min, max] in normalized units/sec.
    pub speed: [f64; 2],
    /// Size range [start, end] in px at 1080p.
    pub size: [f64; 2],
    /// Color gradient stops.
    #[serde(default)]
    pub color_gradient: Vec<ColorStop>,
    /// Emitter type: "box" or "sphere".
    #[serde(default = "default_emitter_type")]
    pub emitter_type: String,
    /// Emission rate (particles per second). 0 = burst all at once.
    #[serde(default)]
    pub rate: f64,
    /// Sprite sheet grid dimensions: columns and rows (both default to 1 = single frame).
    #[serde(default = "default_one")]
    pub spr_cols: u32,
    #[serde(default = "default_one")]
    pub spr_rows: u32,
    /// True if animation frames advance sequentially over the particle's lifetime;
    /// false if each particle picks a random fixed frame at birth.
    #[serde(default)]
    pub is_sequence: bool,
    /// Directional velocity range in UV/s: `[[xmin, ymin], [xmax, ymax]]`.
    /// When set, each particle's initial velocity is sampled uniformly from this box.
    /// When absent, a random direction with magnitude in `speed` range is used.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vel_dir: Option<[[f64; 2]; 2]>,
    /// Emitter centre in UV space [0,1] × [0,1].  Defaults to [0.5, 0.5] (screen centre).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub emitter_origin: Option<[f64; 2]>,
    /// Sphere emitter radii in UV units [x_radius, y_radius].
    /// When both values are equal it's a circle; when different it's an ellipse.
    /// Defaults to [0.5, 0.5] (full-screen disk) when absent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub emitter_radius: Option<[f64; 2]>,
    /// Minimum birth size in px at 1080p.  When set, each particle spawns with a random
    /// size in [size_min, size[0]] that stays constant for its lifetime (WE sizerandom).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size_min: Option<f64>,
    /// Alpha fade-in duration as a fraction of particle lifetime [0,1].
    /// Alpha ramps from 0→1 over the first `fade_in` fraction of lifetime.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fade_in: Option<f64>,
    /// Alpha fade-out start as a fraction of particle lifetime [0,1].
    /// Alpha ramps from 1→0 between `fade_out` and end of lifetime.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fade_out: Option<f64>,
    /// Signed local XY scale applied before object rotation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sprite_scale: Option<[f64; 2]>,
    /// Birth orientation in radians; absent preserves native random orientation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub birth_angle: Option<[f64; 2]>,
    /// Angular velocity range in radians/sec [min, max].
    /// Each particle spawns with a random angular velocity in this range.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub angular_velocity: Option<[f64; 2]>,
    /// Turbulent random velocity speed range in UV/s [min, max].
    /// When set, each particle receives an *additional* random-direction velocity
    /// with magnitude sampled from this range (from WE turbulentvelocityrandom).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turb_speed: Option<[f64; 2]>,
    /// WE `spritetrail` renderer: each quad is stretched along its velocity
    /// (genericparticle's TRAILRENDERER). `[length, max_length, min_length,
    /// m00, m01, m10, m11, size_unit]`: the trail settings in object-local
    /// units, the object's local-to-UV linear map (row-major, UV y down), and
    /// local units per 1080p px of `size`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trail: Option<[f64; 8]>,
    /// WE `movement` drag: velocity *= max(0, 1 - drag * dt) each step.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drag: Option<f64>,
    /// WE `colorchange`: colour multiplied by start -> end RGB, held before
    /// `starttime` and after `endtime` (fractions of life):
    /// `[r0, g0, b0, r1, g1, b1, starttime, endtime]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_change: Option<[f64; 8]>,
    /// The WE particle definition itself, simulated by the harness as WE does:
    /// `{model, sizeK, objAngle, maxcount, emitter, initializer, operator,
    /// controlpoint, override, starttime}`. `model` maps object-local units
    /// (y up) to UV (y down): `[m00, m01, m10, m11, tx, ty]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub we: Option<serde_json::Value>,
}

fn default_emitter_type() -> String {
    "box".to_string()
}
fn default_one() -> u32 {
    1
}

/// A single pass in a multi-pass shader effect.
///
/// When a `LayerDef` has a non-empty `passes` field, the layer renders multiple
/// shader programs in sequence. Pass 0 uses `LayerDef::src`; passes 1..N use
/// How a keyframe track continues past its last frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TrackMode {
    /// Play once, then hold the last value.
    Single,
    /// Restart from frame 0 after `length` frames.
    #[default]
    Loop,
    /// Play forwards, then backwards, and so on.
    Mirror,
}

/// A keyframe's curve handle, relative to the keyframe: `[frames, value]`.
pub type KeyframeHandle = [f64; 2];

/// One keyframe of one channel.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Keyframe {
    pub frame: f64,
    pub value: f64,
    /// Incoming curve handle; absent means a straight segment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub back: Option<KeyframeHandle>,
    /// Outgoing curve handle; absent means a straight segment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub front: Option<KeyframeHandle>,
}

/// A keyframe animation of a value (converted Wallpaper Engine timelines).
/// A segment between two keyframes is a cubic Bézier through their handles,
/// or a straight line where both handles are absent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeyframeTrack {
    /// Frames per second of the track's frame numbers.
    pub fps: f64,
    /// Length of one cycle in frames.
    pub length: f64,
    #[serde(default)]
    pub mode: TrackMode,
    /// Loop mode: interpolate from the last keyframe back to the first,
    /// instead of holding the last value until the cycle restarts.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub wrap: bool,
    /// One keyframe list per component (1 for a number, 3 for a colour).
    pub channels: Vec<Vec<Keyframe>>,
}

/// `ShaderPass::src`. The output of each pass is fed as `iChannel0` into the
/// next pass (unless overridden via `inputs`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShaderPass {
    /// GLSL fragment source file relative to wallpaper dir.
    pub src: String,
    /// Per-pass blend mode. Only the final pass's blend mode is used when
    /// compositing the layer result onto the scene accumulator.
    #[serde(default)]
    pub blend_mode: BlendMode,
    /// iChannel inputs for this pass.
    /// Key 0 = previous pass output (auto-wired if not present).
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub inputs: HashMap<u8, String>,
    /// Per-channel wrap/filter config for this pass's iChannel inputs.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub input_configs: HashMap<u8, InputConfig>,
    /// Per-pass user-configurable properties.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub properties: HashMap<String, PropertyDef>,
    /// Properties driven by a script, keyed like `properties`: see
    /// [`LayerDef::property_scripts`].
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub property_scripts: HashMap<String, String>,
    /// Properties driven by a keyframe track: see
    /// [`LayerDef::property_animations`].
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub property_animations: HashMap<String, KeyframeTrack>,
    /// Inputs that are one of the effect's downscaled buffers, by slot: the
    /// buffer's divisor (WE's effect.json `fbos[].scale`). The harness renders
    /// every pass at full size, so it reports the input's resolution divided
    /// by this, which makes a blur's texel steps as wide as WE's.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub input_scales: HashMap<u8, f64>,
    /// Name of the WE effect fbo this pass writes (effect.json `target`),
    /// when a later pass other than the next one reads it by name. Such an
    /// input is `"__fbo:<name>"` in `inputs`. Absent for a linear chain,
    /// where each pass simply feeds the next.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// The target fbo's downscale divisor (effect.json fbos `scale`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_scale: Option<f64>,
    /// On the first entry of `passes` only: the fbo name under which the
    /// layer's own output (effect pass 0) is read later, with its scale. The
    /// layer shader is not a `ShaderPass`, so its target lives here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_target: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_target_scale: Option<f64>,
}

/// A group of related layers that map to a single WE scene object.
///
/// Groups exist purely for organizational purposes in the creator UI.
/// The render order of all layers is determined by `MuralManifest::layers`
/// regardless of group membership.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LayerGroup {
    pub id: String,
    pub name: String,
    /// Whether the group is collapsed in the creator UI.
    #[serde(default)]
    pub collapsed: bool,
    /// IDs of layers in this group (render order, bottom-first).
    pub layers: Vec<String>,
}

/// Text alignment within the layer canvas.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "lowercase")]
pub enum TextAlign {
    Left,
    #[default]
    Center,
    Right,
}

/// Text rendering configuration for Text layers.
///
/// The text is rendered via Canvas 2D into a viewport-sized texture each frame
/// (static layers render once; dynamic layers re-render every frame for token
/// substitution). Tokens: `{time}`, `{date}`, `{weekday}`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TextConfig {
    /// Text content. May contain dynamic tokens: `{time}`, `{date}`, `{weekday}`.
    pub content: String,
    /// CSS font-family stack (e.g. `"Ubuntu, sans-serif"`). Default: `"sans-serif"`.
    #[serde(default = "default_font_family")]
    pub font_family: String,
    /// Font size in pixels at 1080p. Scaled proportionally at other resolutions.
    #[serde(default = "default_font_size")]
    pub font_size: f64,
    /// Text color as a CSS color string (hex, rgb, etc.). Default: `"#ffffff"`.
    #[serde(default = "default_text_color")]
    pub color: String,
    /// Horizontal alignment. Default: `center`.
    #[serde(default)]
    pub align: TextAlign,
    /// When `true`, dynamic tokens are evaluated and the texture re-rendered every frame.
    #[serde(default)]
    pub dynamic: bool,
}

fn default_font_family() -> String {
    "sans-serif".to_string()
}
fn default_font_size() -> f64 {
    48.0
}
fn default_text_color() -> String {
    "#ffffff".to_string()
}

/// A single layer in a Scene wallpaper.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LayerDef {
    /// Pixel size of the texture a WE effect chain on this layer reads, when
    /// it is not the layer's image: a compose layer's object `size`. WE's
    /// `g_Texture0Resolution` is that size, so texel-stepped kernels (blur)
    /// spread by the layer's scale on screen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub texture_size: Option<[f64; 2]>,
    /// Unique identifier (alphanumeric + hyphens).
    pub id: String,
    /// Display name shown in the layer stack.
    pub name: String,
    /// Content type of this layer.
    #[serde(rename = "type")]
    pub layer_type: LayerType,
    /// Source file path relative to wallpaper directory.
    /// Required for shader/video/image; absent for color layers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub src: Option<String>,
    /// Whether the layer is visible during compositing.
    #[serde(default = "default_true")]
    pub visible: bool,
    /// Opacity in 0.0–1.0 range.
    #[serde(default = "default_opacity")]
    pub opacity: f64,
    /// How this layer blends with the layers beneath it.
    #[serde(default)]
    pub blend_mode: BlendMode,
    /// User-configurable properties (shader layers only).
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub properties: HashMap<String, PropertyDef>,
    /// Properties whose value a script computes every frame, keyed like
    /// `properties`. The script is a Wallpaper Engine SceneScript module
    /// exporting `update(value)` (and optionally `init(value)`); the property's
    /// default is its starting value. Converted WE scenes only.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub property_scripts: HashMap<String, String>,
    /// Properties animated by a keyframe track, keyed like `properties`
    /// (colours have three channels, 0–1). Converted WE scenes only.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub property_animations: HashMap<String, KeyframeTrack>,
    /// Keyframe track for `opacity` (one channel), replacing it while it plays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity_animation: Option<KeyframeTrack>,
    /// SceneScript module whose `update(value)` sets `opacity` each frame
    /// (a WE object's scripted alpha). Converted WE scenes only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity_script: Option<String>,
    /// Loop the video (video layers only).
    #[serde(default = "default_true")]
    pub loop_video: bool,
    /// Video fit mode (video layers only).
    #[serde(default = "default_fit")]
    pub fit: VideoFit,
    /// Mute the video (video layers only).
    #[serde(default)]
    pub muted: bool,
    /// Solid color as a hex string (color layers only, e.g. "#1a3a5c").
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Spatial transform (position / scale / rotation / anchor).
    /// Defaults to identity — fullscreen quad, no rotation.
    #[serde(default)]
    pub transform: LayerTransform,
    /// Native Mural mouse-parallax strength. The layer origin is offset by
    /// `parallax × mouseCenterXY`. Kept scalar for manifest compatibility.
    #[serde(default)]
    pub parallax: f64,
    /// Wallpaper Engine camera-parallax parameters. Converted layers use this
    /// per-axis contract instead of the native scalar above.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub we_parallax: Option<WeParallax>,

    // ── Phase 2: iChannel inputs and mask ─────────────────────────────────────
    /// iChannel texture inputs for shader layers.
    /// Key: channel index (0–3).  Value: source layer ID (must be rendered before this layer).
    /// The named layer's FBO texture is bound to `iChannel<key>` before the draw call.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub inputs: HashMap<u8, String>,
    /// ID of another layer whose luminance is used as an alpha mask for this layer.
    /// Applied after the layer renders, before compositing onto the accumulator.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mask_id: Option<String>,
    /// Sprite sheet animation (image layers only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sprite_sheet: Option<SpriteSheet>,
    /// Puppet warp mesh (image layers only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub puppet: Option<PuppetConfig>,
    /// Text rendering config (text layers only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_config: Option<TextConfig>,
    /// Per-channel texture sampling configuration (shader layers only).
    /// Key: channel index (0–3). Controls wrap and filter for each iChannel.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub input_configs: HashMap<u8, InputConfig>,
    /// Custom vertex shader source (scene shader/particle layers only).
    /// When set, overrides the harness default transform vertex shader.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vertex_src: Option<String>,
    /// Particle system configuration (particle layers only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub particle_config: Option<ParticleConfig>,
    /// Additional shader passes for multi-pass effects.
    /// When non-empty, `src` is pass 0 and each entry here is a subsequent pass.
    /// Intermediate results are chained via iChannel0 automatically.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub passes: Vec<ShaderPass>,
}

/// Wallpaper Engine camera parallax retained without collapsing its two depth
/// axes. `amount`, `influence`, and `delay` are the authored scene settings.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WeParallax {
    pub enabled: bool,
    pub amount: f64,
    pub influence: f64,
    pub delay: f64,
    pub depth: [f64; 2],
}

fn default_opacity() -> f64 {
    1.0
}

/// A user-configurable property exposed in the Mural UI.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum PropertyDef {
    Color {
        label: String,
        default: String,
        /// Optional explicit GLSL uniform name (shader type only).
        #[serde(skip_serializing_if = "Option::is_none")]
        uniform: Option<String>,
    },
    Slider {
        label: String,
        default: f64,
        min: f64,
        max: f64,
        #[serde(skip_serializing_if = "Option::is_none")]
        step: Option<f64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        uniform: Option<String>,
    },
    Toggle {
        label: String,
        default: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        uniform: Option<String>,
    },
    Select {
        label: String,
        default: String,
        options: Vec<SelectOption>,
        #[serde(skip_serializing_if = "Option::is_none")]
        uniform: Option<String>,
        /// The Wallpaper Engine combo's values are JSON numbers. Pages compare
        /// them strictly (`switch (mode) { case 1: ... }`), so they must reach
        /// `wallpaperPropertyListener` as numbers, not as these strings.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        numeric: bool,
    },
    Text {
        label: String,
        default: String,
        // Text properties are not injected as GLSL uniforms.
    },
    /// A material vector a scene script drives (WE's scripted `vec2`
    /// perspective points and the like): a uniform, not a user control.
    Vector {
        label: String,
        default: Vec<f64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        uniform: Option<String>,
    },
}

impl PropertyDef {
    /// Get the display label.
    #[allow(dead_code)]
    pub fn label(&self) -> &str {
        match self {
            Self::Color { label, .. } => label,
            Self::Slider { label, .. } => label,
            Self::Toggle { label, .. } => label,
            Self::Select { label, .. } => label,
            Self::Text { label, .. } => label,
            Self::Vector { label, .. } => label,
        }
    }

    /// Update the default value from a JSON value.  Type mismatches are silently ignored.
    pub fn set_default(&mut self, value: &serde_json::Value) {
        match self {
            Self::Color { default, .. }
            | Self::Select { default, .. }
            | Self::Text { default, .. } => {
                if let Some(s) = value.as_str() {
                    *default = s.to_string();
                }
            }
            Self::Slider { default, .. } => {
                if let Some(n) = value.as_f64() {
                    *default = n;
                }
            }
            Self::Toggle { default, .. } => {
                if let Some(b) = value.as_bool() {
                    *default = b;
                }
            }
            Self::Vector { default, .. } => {
                if let Some(v) = value.as_array() {
                    *default = v.iter().filter_map(|x| x.as_f64()).collect();
                }
            }
        }
    }

    /// Get the default value as a JSON-compatible serde_json::Value.
    pub fn default_value(&self) -> serde_json::Value {
        match self {
            Self::Color { default, .. } => serde_json::Value::String(default.clone()),
            Self::Slider { default, .. } => {
                serde_json::json!(default)
            }
            Self::Toggle { default, .. } => serde_json::Value::Bool(*default),
            Self::Select { default, .. } => serde_json::Value::String(default.clone()),
            Self::Text { default, .. } => serde_json::Value::String(default.clone()),
            Self::Vector { default, .. } => serde_json::json!(default),
        }
    }

    /// Derive the GLSL uniform variable name for this property.
    ///
    /// Uses the explicit `uniform` field if set, otherwise derives from the
    /// property key: camelCased and prefixed with `u` if not already present.
    pub fn uniform_name(&self, property_key: &str) -> Option<String> {
        let explicit = match self {
            Self::Color { uniform, .. } => uniform.clone(),
            Self::Slider { uniform, .. } => uniform.clone(),
            Self::Toggle { uniform, .. } => uniform.clone(),
            Self::Select { uniform, .. } => uniform.clone(),
            Self::Text { .. } => return None, // text has no uniform
            Self::Vector { uniform, .. } => uniform.clone(),
        };

        Some(explicit.unwrap_or_else(|| derive_uniform_name(property_key)))
    }

    /// The GLSL type declaration fragment for this property (e.g. "vec3", "float").
    /// Returns None for Text (no uniform).
    pub fn glsl_type(&self) -> Option<&'static str> {
        match self {
            Self::Color { .. } => Some("vec3"),
            Self::Slider { .. } => Some("float"),
            Self::Toggle { .. } => Some("float"), // 0.0/1.0 for GLSL ES compat
            Self::Select { .. } => Some("int"),
            Self::Text { .. } => None,
            Self::Vector { default, .. } => Some(match default.len() {
                2 => "vec2",
                3 => "vec3",
                _ => "vec4",
            }),
        }
    }
}

/// An option within a Select property.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SelectOption {
    pub value: String,
    pub label: String,
}

/// A named group of properties for display organization in the inspector.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PropertyGroup {
    pub label: String,
    /// Property keys belonging to this group, in display order.
    pub properties: Vec<String>,
}

/// Parsed `mural.json` manifest.
/// Manifest `audio_gain`: how mural-runtime scales `MuralAudio` levels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum AudioGainMode {
    #[default]
    Auto,
    Fixed,
}

/// Legacy SDR camera bloom authored by Wallpaper Engine scenes.
///
/// This is deliberately separate from layer effects: it is a final scene
/// post-process and is only emitted by the WE converter for non-HDR scenes.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LegacyBloom {
    pub strength: f64,
    pub threshold: f64,
}

/// Wallpaper Engine orthographic camera zoom (`general.zoom`): the camera
/// shows the scene size divided by the zoom, about the scene centre.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CameraZoom {
    pub value: f64,
    /// Keyframe track when the zoom is animated (e.g. an intro push-out).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anim: Option<KeyframeTrack>,
}

/// One Wallpaper Engine camera path (`camera.paths` file entry): keyframes
/// over `duration` seconds; paths play in sequence and loop.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CameraPathSegment {
    pub duration: f64,
    pub keys: Vec<CameraPathKey>,
}

/// A camera path keyframe: the view centre offset from the scene centre
/// (scene pixels, y up) and the zoom, at `t` seconds into its path.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CameraPathKey {
    pub t: f64,
    pub center: [f64; 2],
    pub zoom: f64,
}

/// Wallpaper Engine camera shake (`general.camerashake*`): a whole-scene
/// camera offset the harness adds to every transformed layer.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CameraShake {
    pub amplitude: f64,
    pub speed: f64,
    pub roughness: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MuralManifest {
    pub version: String,
    #[serde(rename = "type", alias = "wallpaper_type")]
    pub wallpaper_type: WallpaperType,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub tags: Vec<String>,
    pub entry: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview: Option<String>,
    #[serde(default)]
    pub audio: bool,
    /// How `MuralAudio` levels are scaled: `auto` (default; normalised against
    /// the recent peak, independent of system volume) or `fixed` (follow volume).
    /// `MuralAudio.raw` always carries the fixed-gain levels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_gain: Option<AudioGainMode>,
    /// Authored size [w, h] of a scene's coordinate space (converted Wallpaper
    /// Engine scenes). The scene covers the screen at this aspect ratio,
    /// cropping the excess; absent = layers stretch to the screen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scene_size: Option<[f64; 2]>,
    /// Optional final-pass bloom for explicitly enabled legacy SDR WE scenes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legacy_bloom: Option<LegacyBloom>,
    /// Camera shake for WE scenes that enable it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera_shake: Option<CameraShake>,
    /// Wallpaper Engine camera zoom for scenes that set one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera_zoom: Option<CameraZoom>,
    /// Wallpaper Engine HDR scene (`general.hdr`): render targets keep values
    /// outside 0-1. Without it WE renders through 8-bit targets that clamp
    /// every pass, which some effects rely on.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hdr: bool,
    /// Wallpaper Engine camera paths (`camera.paths`) for scenes that set them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera_path: Option<Vec<CameraPathSegment>>,
    /// Opt into now-playing media injection (`window.MuralMedia` + iMedia* shader
    /// uniforms): MPRIS metadata, album art, and synced lyrics.
    #[serde(default)]
    pub media: bool,
    /// Compatibility switch: run this wallpaper's `mural-runtime` with WebKit's
    /// DMA-BUF renderer disabled (`WEBKIT_DISABLE_DMABUF_RENDERER=1`) for pages
    /// it composites blank. Affects only this wallpaper's process.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub disable_dmabuf: bool,
    /// Scene objects that scene scripts reach through `thisScene.getLayer`:
    /// `{name, origin, angles, scale, visible, scripts: {field: source}}`.
    /// Converted WE scenes only.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub script_layers: Vec<serde_json::Value>,
    /// The WE project's user property values by name, which scene scripts
    /// read as `engine.userProperties`. Converted WE scenes only.
    #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
    pub user_properties: serde_json::Map<String, serde_json::Value>,
    #[serde(default)]
    pub properties: HashMap<String, PropertyDef>,

    // Video-type specific fields
    #[serde(default = "default_true")]
    pub loop_video: bool,
    #[serde(default = "default_fit")]
    pub fit: VideoFit,
    #[serde(default)]
    pub muted: bool,

    // Scene-type fields
    /// Ordered list of layers (bottom = index 0, top = last index).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layers: Vec<LayerDef>,
    /// Layer groups for organizational hierarchy (creator UI only).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<LayerGroup>,
    /// Property groups for inspector display organization.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub property_groups: Vec<PropertyGroup>,
    /// Offscreen passes of a shader wallpaper, rendered in order before the
    /// entry shader each frame. See [`ShaderBuffer`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub buffers: Vec<ShaderBuffer>,
    /// Where a converted wallpaper came from. `None` for wallpapers made in
    /// Studio; a remix drops it, becoming the user's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<ManifestSource>,
}

/// An offscreen pass of a shader wallpaper: a fragment shader rendering into a
/// texture that keeps its contents between frames.
///
/// Every pass (the buffers and the entry shader) can sample it as
/// `uniform sampler2D <name>`, with its pixel size in `uniform vec2 <name>Size`.
/// A buffer sampling itself, or one listed after it, reads the previous frame;
/// that is what lets a shader carry state.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ShaderBuffer {
    /// Sampler name; a GLSL identifier.
    pub name: String,
    /// GLSL fragment shader file, relative to the wallpaper directory.
    pub entry: String,
    /// Fixed size in pixels. Absent = follow the screen (see `scale`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<[u32; 2]>,
    /// Fraction of the screen size when `size` is absent (default 1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<f64>,
    /// 32-bit float channels, for values outside 0-1 (positions, velocities).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub float: bool,
    /// Sample with linear filtering instead of nearest.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub linear: bool,
}

/// The original a converted wallpaper was made from, linking the native
/// version to its library card.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ManifestSource {
    /// `steam_workshop` for Wallpaper Engine items.
    pub kind: String,
    /// The Workshop item id, when the original came from the Workshop.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workshop_id: Option<String>,
    /// Directory of the original when it was converted.
    pub original_path: String,
    /// RFC 3339 time of conversion.
    pub converted_at: String,
    /// Mural version whose converter produced it.
    pub converter: String,
    /// What the converter could not reproduce (absent for older conversions).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fidelity: Option<crate::wallpaper::we::fidelity::Fidelity>,
}

fn default_true() -> bool {
    true
}

fn default_fit() -> VideoFit {
    VideoFit::Cover
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum VideoFit {
    #[default]
    Cover,
    Contain,
    Stretch,
}

impl MuralManifest {
    /// Load and parse a `mural.json` manifest from the given wallpaper directory.
    pub fn load(wallpaper_dir: &Path) -> Result<Self> {
        let manifest_path = wallpaper_dir.join("mural.json");
        let content = std::fs::read_to_string(&manifest_path)
            .with_context(|| format!("Failed to read mural.json at {:?}", manifest_path))?;
        let manifest: Self = serde_json::from_str(&content)
            .with_context(|| format!("Failed to parse mural.json at {:?}", manifest_path))?;
        Ok(manifest)
    }

    /// Absolute path to the entry file.
    pub fn entry_path(&self, wallpaper_dir: &Path) -> PathBuf {
        wallpaper_dir.join(&self.entry)
    }

    /// Absolute path to the preview image, if configured and present.
    #[allow(dead_code)]
    pub fn preview_path(&self, wallpaper_dir: &Path) -> Option<PathBuf> {
        self.preview.as_ref().map(|p| wallpaper_dir.join(p))
    }

    /// Serialize and write `mural.json` back to the wallpaper directory.
    pub fn save(&self, wallpaper_dir: &Path) -> Result<()> {
        let path = wallpaper_dir.join("mural.json");
        let content =
            serde_json::to_string_pretty(self).context("Failed to serialize mural.json")?;
        std::fs::write(&path, content)
            .with_context(|| format!("Failed to write mural.json at {:?}", path))?;
        Ok(())
    }

    /// Persist a property's new default value into the manifest's in-memory state.
    ///
    /// The property name may be either a plain key (for top-level `properties`)
    /// or `"layerId.propKey"` (for a layer-scoped property in `layers`).
    pub fn update_property_default(&mut self, name: &str, value: &serde_json::Value) {
        if let Some((layer_id, prop_key)) = name.split_once('.') {
            // Layer-scoped property.
            if let Some(layer) = self.layers.iter_mut().find(|l| l.id == layer_id) {
                if let Some(prop) = layer.properties.get_mut(prop_key) {
                    prop.set_default(value);
                }
            }
        } else {
            // Top-level property.
            if let Some(prop) = self.properties.get_mut(name) {
                prop.set_default(value);
            }
        }
    }

    /// Return all properties with their resolved default values as a JSON map.
    pub fn default_property_values(&self) -> HashMap<String, serde_json::Value> {
        self.properties
            .iter()
            .map(|(k, v)| (k.clone(), v.default_value()))
            .collect()
    }

    /// Generate the GLSL uniform declarations for all shader properties.
    /// Returns an empty string for non-shader types.
    pub fn glsl_uniform_declarations(&self) -> String {
        if self.wallpaper_type != WallpaperType::Shader {
            return String::new();
        }
        self.properties
            .iter()
            .filter_map(|(key, prop)| {
                let glsl_type = prop.glsl_type()?;
                let uniform_name = prop.uniform_name(key)?;
                Some(format!("uniform {} {};", glsl_type, uniform_name))
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// Detect whether a directory contains a Mural native wallpaper.
pub fn is_mural_wallpaper(path: &Path) -> bool {
    path.join("mural.json").exists()
}

/// Derive a GLSL uniform variable name from a property key.
/// Converts snake_case to uCamelCase.
fn derive_uniform_name(key: &str) -> String {
    let camel: String = key
        .split('_')
        .enumerate()
        .map(|(i, word)| {
            if i == 0 {
                word.to_string()
            } else {
                let mut chars = word.chars();
                match chars.next() {
                    None => String::new(),
                    Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                }
            }
        })
        .collect();

    if camel.starts_with('u') && camel.len() > 1 {
        camel
    } else {
        format!("u{}{}", &camel[..1].to_uppercase(), &camel[1..])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_derive_uniform_name() {
        assert_eq!(derive_uniform_name("speed"), "uSpeed");
        assert_eq!(derive_uniform_name("scheme_color"), "uSchemeColor");
        assert_eq!(derive_uniform_name("uColor"), "uColor");
        assert_eq!(derive_uniform_name("my_long_prop"), "uMyLongProp");
    }

    #[test]
    fn test_manifest_parse() {
        let json = r##"{
            "version": "1",
            "type": "shader",
            "title": "Test Shader",
            "entry": "main.glsl",
            "properties": {
                "speed": {
                    "type": "slider",
                    "label": "Speed",
                    "default": 1.0,
                    "min": 0.1,
                    "max": 5.0
                },
                "color": {
                    "type": "color",
                    "label": "Tint",
                    "default": "#ff6030"
                }
            }
        }"##;
        let manifest: MuralManifest = serde_json::from_str(json).unwrap();
        assert_eq!(manifest.wallpaper_type, WallpaperType::Shader);
        assert_eq!(manifest.properties.len(), 2);

        let decls = manifest.glsl_uniform_declarations();
        assert!(decls.contains("uniform float uSpeed;"));
        assert!(decls.contains("uniform vec3 uColor;"));
    }

    #[test]
    fn test_scene_layers_round_trip() {
        // A layer with no transform/parallax fields should deserialise with defaults.
        let json_with_layers = r##"{
            "version": "1",
            "type": "scene",
            "title": "Test Scene",
            "entry": "__scene_harness.html",
            "layers": [
                {
                    "id": "bg",
                    "name": "Background",
                    "type": "shader",
                    "src": "bg.glsl",
                    "visible": true,
                    "opacity": 1.0,
                    "blend_mode": "normal"
                }
            ]
        }"##;
        let scene: MuralManifest = serde_json::from_str(json_with_layers).unwrap();
        assert_eq!(scene.wallpaper_type, WallpaperType::Scene);
        assert_eq!(scene.layers.len(), 1);
        assert_eq!(scene.layers[0].id, "bg");

        // Default transform identity
        let xform = &scene.layers[0].transform;
        assert_eq!(xform.origin, [0.5, 0.5]);
        assert_eq!(xform.scale, [1.0, 1.0]);
        assert_eq!(xform.rotation, 0.0);
        assert_eq!(xform.anchor, [0.5, 0.5]);
        assert_eq!(scene.layers[0].parallax, 0.0);
    }

    #[test]
    fn test_layer_transform_round_trip() {
        // A layer with explicit transform/parallax values should survive serde round-trip.
        let json = r##"{
            "version": "1",
            "type": "scene",
            "title": "T",
            "entry": "__scene_harness.html",
            "layers": [{
                "id": "pip",
                "name": "PiP",
                "type": "color",
                "color": "#ff0000",
                "visible": true,
                "opacity": 0.8,
                "blend_mode": "normal",
                "transform": {
                    "origin": [0.75, 0.75],
                    "scale": [0.25, 0.25],
                    "rotation": 45.0,
                    "anchor": [0.5, 0.5]
                },
                "parallax": 0.3
            }]
        }"##;
        let scene: MuralManifest = serde_json::from_str(json).unwrap();
        let layer = &scene.layers[0];
        assert_eq!(layer.transform.origin, [0.75, 0.75]);
        assert_eq!(layer.transform.scale, [0.25, 0.25]);
        assert_eq!(layer.transform.rotation, 45.0);
        assert_eq!(layer.parallax, 0.3);

        // Re-serialise and re-parse to confirm round-trip
        let re = serde_json::to_string(&scene).unwrap();
        let scene2: MuralManifest = serde_json::from_str(&re).unwrap();
        let l2 = &scene2.layers[0];
        assert_eq!(l2.transform.origin, [0.75, 0.75]);
        assert_eq!(l2.transform.scale, [0.25, 0.25]);
        assert_eq!(l2.transform.rotation, 45.0);
        assert_eq!(l2.parallax, 0.3);
    }

    #[test]
    fn test_blend_modes_parse() {
        let modes = [
            ("normal", BlendMode::Normal),
            ("add", BlendMode::Add),
            ("multiply", BlendMode::Multiply),
            ("screen", BlendMode::Screen),
            ("overlay", BlendMode::Overlay),
            ("soft_light", BlendMode::SoftLight),
            ("hard_light", BlendMode::HardLight),
            ("difference", BlendMode::Difference),
            ("exclusion", BlendMode::Exclusion),
            ("color_dodge", BlendMode::ColorDodge),
            ("color_burn", BlendMode::ColorBurn),
            ("lighten", BlendMode::Lighten),
            ("darken", BlendMode::Darken),
            ("subtract", BlendMode::Subtract),
            ("vivid_light", BlendMode::VividLight),
            ("linear_light", BlendMode::LinearLight),
            ("pin_light", BlendMode::PinLight),
            ("hue", BlendMode::Hue),
            ("saturation", BlendMode::Saturation),
            ("color", BlendMode::Color),
            ("luminosity", BlendMode::Luminosity),
        ];
        for (s, expected) in &modes {
            let v: BlendMode = serde_json::from_str(&format!("\"{}\"", s)).unwrap();
            assert_eq!(v, *expected, "blend mode '{}' did not parse correctly", s);
        }
    }

    #[test]
    fn test_inputs_and_mask_round_trip() {
        let json = r##"{
            "version": "1",
            "type": "scene",
            "title": "T",
            "entry": "__scene_harness.html",
            "layers": [
                {
                    "id": "base",
                    "name": "Base",
                    "type": "shader",
                    "src": "base.glsl",
                    "visible": true,
                    "opacity": 1.0,
                    "blend_mode": "normal"
                },
                {
                    "id": "fx",
                    "name": "FX",
                    "type": "shader",
                    "src": "fx.glsl",
                    "visible": true,
                    "opacity": 1.0,
                    "blend_mode": "normal",
                    "inputs": { "0": "base" },
                    "mask_id": "base"
                }
            ]
        }"##;
        let scene: MuralManifest = serde_json::from_str(json).unwrap();
        let fx = &scene.layers[1];
        assert_eq!(fx.inputs.get(&0), Some(&"base".to_string()));
        assert_eq!(fx.mask_id.as_deref(), Some("base"));

        // layers with no inputs/mask_id should have empty defaults
        let base = &scene.layers[0];
        assert!(base.inputs.is_empty());
        assert!(base.mask_id.is_none());

        // round-trip
        let re = serde_json::to_string(&scene).unwrap();
        let scene2: MuralManifest = serde_json::from_str(&re).unwrap();
        assert_eq!(scene2.layers[1].inputs.get(&0), Some(&"base".to_string()));
        assert_eq!(scene2.layers[1].mask_id.as_deref(), Some("base"));
    }

    #[test]
    fn test_layer_transform_default_is_identity() {
        let t = LayerTransform::default();
        assert_eq!(t.origin, [0.5, 0.5]);
        assert_eq!(t.scale, [1.0, 1.0]);
        assert_eq!(t.rotation, 0.0);
        assert_eq!(t.anchor, [0.5, 0.5]);
    }

    #[test]
    fn test_text_layer_round_trip() {
        let json = r##"{
            "version": "1",
            "type": "scene",
            "title": "T",
            "entry": "__scene_harness.html",
            "layers": [{
                "id": "clock",
                "name": "Clock",
                "type": "text",
                "visible": true,
                "opacity": 1.0,
                "blend_mode": "normal",
                "text_config": {
                    "content": "{time}",
                    "font_family": "Ubuntu, sans-serif",
                    "font_size": 72.0,
                    "color": "#ffffff",
                    "align": "center",
                    "dynamic": true
                }
            }]
        }"##;
        let scene: MuralManifest = serde_json::from_str(json).unwrap();
        let layer = &scene.layers[0];
        assert_eq!(layer.layer_type, LayerType::Text);
        let tc = layer.text_config.as_ref().unwrap();
        assert_eq!(tc.content, "{time}");
        assert_eq!(tc.font_size, 72.0);
        assert!(tc.dynamic);
        assert_eq!(tc.align, TextAlign::Center);

        // Layer with no text_config should still parse (text_config is optional)
        let json_no_config = r##"{
            "version": "1",
            "type": "scene",
            "title": "T",
            "entry": "__scene_harness.html",
            "layers": [{"id": "t", "name": "T", "type": "text", "visible": true, "opacity": 1.0, "blend_mode": "normal"}]
        }"##;
        let s2: MuralManifest = serde_json::from_str(json_no_config).unwrap();
        assert_eq!(s2.layers[0].layer_type, LayerType::Text);
        assert!(s2.layers[0].text_config.is_none());
    }

    #[test]
    fn test_default_property_values() {
        let json = r#"{
            "version": "1",
            "type": "web",
            "title": "Test",
            "entry": "index.html",
            "properties": {
                "speed": { "type": "slider", "label": "Speed", "default": 2.5, "min": 0.0, "max": 5.0 },
                "enabled": { "type": "toggle", "label": "Enable", "default": true }
            }
        }"#;
        let manifest: MuralManifest = serde_json::from_str(json).unwrap();
        let defaults = manifest.default_property_values();
        assert_eq!(defaults["speed"], serde_json::json!(2.5));
        assert_eq!(defaults["enabled"], serde_json::json!(true));
    }
}
