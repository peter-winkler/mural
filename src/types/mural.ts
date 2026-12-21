/**
 * TypeScript types for the Mural native wallpaper format.
 * Mirrors the Rust structs in src-tauri/src/wallpaper/manifest.rs.
 * See docs/mural-format.md for the full specification.
 */

import { apiCall } from "../utils/bridge";

// ─── Enums ────────────────────────────────────────────────────────────────────

export type WallpaperType = "web" | "shader" | "video" | "scene";

export type VideoFit = "cover" | "contain" | "stretch";

export type BlendMode =
  | "normal" | "add" | "multiply" | "screen" | "overlay"
  | "soft_light" | "hard_light" | "difference" | "exclusion"
  | "color_dodge" | "color_burn" | "lighten" | "darken"
  | "subtract" | "vivid_light" | "linear_light" | "pin_light"
  | "hue" | "saturation" | "color" | "luminosity";

export type LayerType = "shader" | "video" | "image" | "color" | "text" | "particle" | "backdrop";

export type TextureWrap = "repeat" | "clamp_to_edge" | "mirrored_repeat";

export type TextureFilter = "linear" | "nearest";

/** Per-channel texture sampling configuration (shader layers with iChannel inputs). */
export interface InputConfig {
  /** UV wrap mode. Default: "repeat". */
  wrap?: TextureWrap;
  /** Texture filter mode. Default: "linear". */
  filter?: TextureFilter;
}

export type TextAlign = "left" | "center" | "right";

/** Text rendering configuration for Text layers. */
export interface TextConfig {
  /** Text content. Supports tokens: {time}, {date}, {weekday}. */
  content: string;
  /** CSS font-family stack. Default: "sans-serif". */
  font_family: string;
  /** Font size in pixels at 1080p (scaled proportionally). Default: 48. */
  font_size: number;
  /** CSS color string (hex, rgb, etc.). Default: "#ffffff". */
  color: string;
  /** Text alignment. Default: "center". */
  align: TextAlign;
  /** When true, tokens like {time} are evaluated every frame. */
  dynamic: boolean;
}

/** Color stop for particle gradient. */
export interface ColorStop {
  /** Position in [0, 1]. */
  t: number;
  /** CSS hex color. */
  color: string;
  /** Alpha in [0, 1]. */
  alpha: number;
}

/** Particle system configuration. */
export interface ParticleConfig {
  /** Maximum number of live particles. */
  count: number;
  /** Lifetime range in seconds [min, max]. */
  lifetime: [number, number];
  /** Sprite texture path (relative to wallpaper dir), or undefined for SDF circle. */
  sprite?: string;
  /** Gravity in normalized units/sec² [x, y]. */
  gravity: [number, number];
  /** Speed range [min, max] in normalized units/sec. */
  speed: [number, number];
  /** Size range [start, end] in px at 1080p. */
  size: [number, number];
  /** Color gradient stops. */
  color_gradient: ColorStop[];
  /** Emitter type: "box" or "sphere". */
  emitter_type: string;
  /** Emission rate (particles per second). 0 = burst all at once. */
  rate: number;
  /** Additional turbulent random-direction speed [min, max] UV/s (from WE turbulentvelocityrandom). */
  turb_speed?: [number, number];
}

export type WallpaperSource =
  | "steam_workshop"
  | "mural_created"
  | "mural_store";

// ─── Properties ───────────────────────────────────────────────────────────────

export interface ColorProperty {
  type: "color";
  label: string;
  default: string; // hex string e.g. "#c8aa6e"
  uniform?: string;
}

export interface SliderProperty {
  type: "slider";
  label: string;
  default: number;
  min: number;
  max: number;
  step?: number;
  uniform?: string;
}

export interface ToggleProperty {
  type: "toggle";
  label: string;
  default: boolean;
  uniform?: string;
}

export interface SelectOption {
  value: string;
  label: string;
}

export interface SelectProperty {
  type: "select";
  label: string;
  default: string;
  options: SelectOption[];
  uniform?: string;
}

export interface TextProperty {
  type: "text";
  label: string;
  default: string;
}

/** A script-driven shader vector from a converted WE scene; not a user control. */
export interface VectorProperty {
  type: "vector";
  label: string;
  default: number[];
  uniform?: string;
}

export type PropertyDef =
  | ColorProperty
  | SliderProperty
  | ToggleProperty
  | SelectProperty
  | TextProperty
  | VectorProperty;

export type PropertyValue = string | number | boolean;

export type PropertyMap = Record<string, PropertyDef>;
export type PropertyValues = Record<string, PropertyValue>;

// ─── Sprite sheet ─────────────────────────────────────────────────────────────

/** Sprite sheet animation settings for image layers. */
export interface SpriteSheet {
  /** Number of columns in the grid. */
  cols: number;
  /** Number of rows in the grid. */
  rows: number;
  /** Playback speed in frames per second. */
  fps: number;
  /** Total frames to cycle (0 or omitted = cols × rows). */
  frame_count?: number;
}

// ─── Layer ────────────────────────────────────────────────────────────────────

/** Spatial transform for a scene layer.  All coordinates in normalised [0,1] space. */
export interface LayerTransform {
  /** Screen-space centre.  [0.5, 0.5] = centre of screen. */
  origin: [number, number];
  /** Scale relative to fullscreen.  [1.0, 1.0] = full screen. */
  scale: [number, number];
  /** Clockwise rotation in degrees. */
  rotation: number;
  /** Pivot point in layer-local [0,1] space.  [0.5, 0.5] = centre of quad. */
  anchor: [number, number];
}

export const DEFAULT_TRANSFORM: LayerTransform = {
  origin:   [0.5, 0.5],
  scale:    [1.0, 1.0],
  rotation: 0,
  anchor:   [0.5, 0.5],
};

export interface WeParallax {
  enabled: boolean;
  amount: number;
  influence: number;
  delay: number;
  depth: [number, number];
}

export interface LayerDef {
  id: string;
  name: string;
  type: LayerType;
  /** Source file relative to wallpaper dir (required for shader/video/image). */
  src?: string;
  visible: boolean;
  opacity: number;
  blend_mode: BlendMode;
  /** User-configurable properties (shader layers only). */
  properties?: PropertyMap;
  /** SceneScript source per property key; the script's update(value) drives it each frame (converted WE scenes). */
  property_scripts?: Record<string, string>;
  /** Keyframe track per property key (converted WE scenes). */
  property_animations?: Record<string, KeyframeTrack>;
  /** Keyframe track for opacity (converted WE scenes). */
  opacity_animation?: KeyframeTrack;
  /** Loop the video (video layers only). */
  loop_video?: boolean;
  /** Fit mode for video/image layers. */
  fit?: VideoFit;
  /** Mute the video (video layers only). */
  muted?: boolean;
  /** Solid color hex string (color layers only, e.g. "#1a3a5c"). */
  color?: string;
  /** Spatial transform.  Omitted = identity (fullscreen, no rotation). */
  transform?: LayerTransform;
  /** Native Mural mouse-parallax strength (0 = none, negative = inverted). */
  parallax?: number;
  /** Converted Wallpaper Engine per-axis camera-parallax contract. */
  we_parallax?: WeParallax;
  /** iChannel inputs for shader layers: channel index (0-3) → source layer ID. */
  inputs?: Record<number, string>;
  /** Layer ID to use as an alpha mask (luminance → alpha multiplier). */
  mask_id?: string;
  /** Sprite sheet animation (image layers only). */
  sprite_sheet?: SpriteSheet;
  /** Text rendering config (text layers only). */
  text_config?: TextConfig;
  /** Per-channel texture sampling configuration (shader layers only). */
  input_configs?: Record<number, InputConfig>;
  /** Custom vertex shader filename relative to wallpaper dir (scene shader/particle layers only). */
  vertex_src?: string;
  /** Particle system configuration (particle layers only). */
  particle_config?: ParticleConfig;
  /** Additional shader passes (shader layers only). Pass 0 = this layer's src; passes[0] = pass 1, etc. */
  passes?: ShaderPass[];
}

// ─── Multi-pass effects ───────────────────────────────────────────────────────

/** A single pass in a multi-pass shader effect chain. */
export interface ShaderPass {
  /** GLSL fragment source file relative to wallpaper dir. */
  src: string;
  /** Blend mode for this pass (only the final pass's blend is used for compositing). */
  blend_mode: BlendMode;
  /** iChannel inputs: key = channel index (0-3), value = source layer ID or pass key. */
  inputs?: Record<number, string>;
  /** Per-pass properties. */
  properties?: PropertyMap;
  /** SceneScript source per property key (see LayerDef.property_scripts). */
  property_scripts?: Record<string, string>;
  /** Keyframe track per property key (see LayerDef.property_animations). */
  property_animations?: Record<string, KeyframeTrack>;
}

// ─── Layer groups ─────────────────────────────────────────────────────────────

/** An organizational group of related layers (maps to a WE scene object). */
export interface LayerGroup {
  id: string;
  name: string;
  /** Whether the group is collapsed in the creator UI. */
  collapsed?: boolean;
  /** Layer IDs in this group (render order, bottom-first). */
  layers: string[];
}

// ─── Manifest ─────────────────────────────────────────────────────────────────

export interface MuralManifest {
  version: "1";
  wallpaper_type: WallpaperType;
  title: string;
  description: string;
  author: string;
  tags: string[];
  entry: string;
  preview?: string;
  audio: boolean;
  /** MuralAudio scaling: 'auto' (default, volume-independent) or 'fixed'. */
  audio_gain?: AudioGainMode;
  /** Authored scene size [w, h]; the scene covers the screen at this aspect (converted WE scenes). */
  scene_size?: [number, number];
  /** Opt into now-playing media injection (window.MuralMedia + iMedia* uniforms). */
  media?: boolean;
  properties: PropertyMap;
  // Video-specific
  loop_video: boolean;
  fit: VideoFit;
  muted: boolean;
  // Scene-specific
  layers?: LayerDef[];
  /** Layer groups for organizational hierarchy (WE-converted wallpapers). */
  groups?: LayerGroup[];
  /** Property groups for inspector display organization. */
  property_groups?: PropertyGroup[];
  /** Offscreen passes of a shader wallpaper (see docs/mural-format.md, Buffers). */
  buffers?: { name: string; entry: string; size?: [number, number]; scale?: number; float?: boolean; linear?: boolean }[];
  /** Set on converted wallpapers; absent on ones made in Studio. */
  source?: import("./tauri").ManifestSource;
}

export interface PropertyGroup {
  label: string;
  /** Property keys in display order. */
  properties: string[];
}

// ─── Runtime injected APIs (documented for wallpaper authors) ─────────────────

/**
 * window.MuralConfig — injected into web and shader wallpapers before load.
 */
export interface MuralConfig {
  properties: PropertyValues;
  onPropertyChange(
    name: string,
    callback: (value: PropertyValue) => void
  ): () => void;
}

/**
 * window.MuralAudio — always defined; updated ~30×/s when audio: true in mural.json.
 */
export type AudioGainMode = 'auto' | 'fixed';

export interface MuralAudioLevels {
  bass: number;       // 0.0–1.0  20–250 Hz
  mid: number;        // 0.0–1.0  250–4000 Hz
  high: number;       // 0.0–1.0  4000–20000 Hz
  amplitude: number;  // 0.0–1.0  overall RMS
  bands: number[];    // 32 log-spaced bands, index 0 = lowest frequency
}

/**
 * Primary levels use the manifest's `audio_gain` mode (default 'auto':
 * normalised to the recent peak, so independent of system volume).
 * `raw` always carries the fixed-gain levels. See docs/mural-format.md.
 */
export interface MuralAudio extends MuralAudioLevels {
  enabled: boolean;
  gain: AudioGainMode;
  raw: MuralAudioLevels;
}

/** One synced lyric line. */
export interface MuralLyricLine {
  t: number;     // start time in seconds
  text: string;
}

/**
 * window.MuralMedia — now-playing track info, injected when media: true in
 * mural.json. Metadata + album art come from MPRIS; synced lyrics from LRCLIB.
 * Fields refresh ~4×/sec; `position` is extrapolated for smooth lyric sync.
 * A `muralmediachange` event fires on the window when the track changes.
 */
export interface MuralMedia {
  playing: boolean;
  title: string;
  artist: string;
  album: string;
  artUrl: string;     // album art URL (https or file://); "" if none
  trackId: string;
  position: number;   // seconds
  duration: number;   // seconds
  hasLyrics: boolean;
  lyrics: {
    lines: MuralLyricLine[]; // all timed lines (empty if none)
    index: number;           // current line index, or -1
    current: string;         // current line text, or ""
  };
}

// ─── Wallpaper kind ───────────────────────────────────────────────────────────

export type WallpaperKind =
  | "steam_workshop"
  | "mural_web"
  | "mural_shader"
  | "mural_video"
  | "mural_scene";

// ─── Tauri command wrappers ───────────────────────────────────────────────────

/** Detect the wallpaper kind for a given directory path. */
export async function getWallpaperKind(wallpaperPath: string): Promise<WallpaperKind> {
  return apiCall("get_wallpaper_kind", { wallpaper_path: wallpaperPath });
}

/** Parse and return the mural.json manifest from a wallpaper directory. */
export async function getNativeWallpaperManifest(
  wallpaperPath: string
): Promise<MuralManifest> {
  return apiCall("get_native_wallpaper_manifest", { wallpaper_path: wallpaperPath });
}

/** Return the resolved default property values for a native Mural wallpaper. */
export async function getNativeWallpaperProperties(
  wallpaperPath: string
): Promise<PropertyValues> {
  return apiCall("get_native_wallpaper_properties", { wallpaper_path: wallpaperPath });
}

/** A keyframe animation (docs/mural-format.md, "Converted Wallpaper Engine scenes"). */
export interface KeyframeTrack {
  fps: number;
  /** Cycle length in frames. */
  length: number;
  mode?: "single" | "loop" | "mirror";
  wrap?: boolean;
  /** One keyframe list per component. */
  channels: { frame: number; value: number; back?: [number, number]; front?: [number, number] }[][];
}
