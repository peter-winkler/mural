# Mural Native Wallpaper Format

This document is the authoritative specification for the Mural native wallpaper format. All runtime implementations, creator tooling, and store infrastructure must conform to this spec.

---

## Overview

A Mural native wallpaper is a **directory** containing a `mural.json` manifest and one or more content files. Three wallpaper types are defined:

| Type | Entry file | Renderer |
|---|---|---|
| `web` | HTML file | WebView (webkit2gtk) |
| `shader` | GLSL fragment shader | WebGL harness inside WebView |
| `video` | MP4 / WebM / MKV | MPV |

A `scene` type is reserved for future use and must be rejected by the current runtime with a clear error.

---

## Directory Structure

```
my-wallpaper/
├── mural.json         required — manifest
├── index.html         web type entry (or whatever "entry" specifies)
├── main.glsl          shader type entry
├── video.mp4          video type entry
├── preview.jpg        preview thumbnail (recommended, auto-generated if absent)
└── assets/            optional additional files
```

---

## mural.json Schema

### Common fields (all types)

```json
{
  "version": "1",
  "type": "web",
  "title": "My Wallpaper",
  "description": "A short description.",
  "author": "username",
  "tags": ["Scenic", "Animated"],
  "entry": "index.html",
  "preview": "preview.jpg",
  "audio": false,
  "properties": {}
}
```

| Field | Type | Required | Default | Notes |
|---|---|---|---|---|
| `version` | `"1"` | yes | — | Must be the string `"1"` |
| `type` | string | yes | — | `"web"`, `"shader"`, or `"video"` |
| `title` | string | yes | — | Display name, max 80 chars |
| `description` | string | no | `""` | Long description |
| `author` | string | no | `""` | Creator handle or name |
| `tags` | string[] | no | `[]` | Categorisation tags |
| `entry` | string | yes | — | Relative path to main content file |
| `preview` | string | no | — | Relative path to preview image; generated on first run if absent |
| `audio` | bool | no | `false` | Opt into audio reactivity injection |
| `audio_gain` | `"auto"` \| `"fixed"` | no | `"auto"` | How `MuralAudio` levels (and `iAudio*` uniforms) are scaled; see [Audio gain](#audio-gain) |
| `media` | bool | no | `false` | Opt into now-playing media (`window.MuralMedia` + `iMedia*` uniforms): metadata, album art, synced lyrics |
| `properties` | object | no | `{}` | User-configurable properties (see below) |

### Type-specific fields

**`type: "video"` only:**

```json
{
  "loop": true,
  "fit": "cover",
  "muted": false
}
```

| Field | Type | Default | Notes |
|---|---|---|---|
| `loop` | bool | `true` | Loop the video |
| `fit` | string | `"cover"` | `"cover"`, `"contain"`, or `"stretch"` |
| `muted` | bool | `false` | Mute audio track; overridden to `true` when `audio: false` |

`web` and `shader` types have no additional top-level fields beyond the common set.

---

## Properties

Properties define user-adjustable parameters exposed in the Mural UI. Each property is a key in the `properties` object.

```json
"properties": {
  "scheme_color": {
    "type": "color",
    "label": "Color Scheme",
    "default": "#c8aa6e"
  },
  "speed": {
    "type": "slider",
    "label": "Animation Speed",
    "default": 1.0,
    "min": 0.1,
    "max": 5.0,
    "step": 0.1
  }
}
```

### Property types

**`color`**
```json
{
  "type": "color",
  "label": "Display Label",
  "default": "#rrggbb"
}
```
Rendered as a color picker. Hex string value.

**`slider`**
```json
{
  "type": "slider",
  "label": "Display Label",
  "default": 1.0,
  "min": 0.0,
  "max": 10.0,
  "step": 0.1
}
```
`step` is optional; defaults to `(max - min) / 100`. Rendered as a range slider.

**`toggle`**
```json
{
  "type": "toggle",
  "label": "Display Label",
  "default": true
}
```
Boolean. Rendered as a switch.

**`select`**
```json
{
  "type": "select",
  "label": "Display Label",
  "default": "fast",
  "options": [
    { "value": "slow",   "label": "Slow" },
    { "value": "normal", "label": "Normal" },
    { "value": "fast",   "label": "Fast" }
  ]
}
```
Rendered as a dropdown.

**`text`**
```json
{
  "type": "text",
  "label": "Display Label",
  "default": "Hello"
}
```
Rendered as a text input. Not available as a GLSL uniform (web type only).

### Shader uniform mapping

For `type: "shader"` wallpapers, each property is automatically compiled into a GLSL uniform. The uniform variable name is determined by:

1. An explicit `"uniform"` field on the property, if present: `"uniform": "uMyVar"`
2. Otherwise: the property key is camelCased and prefixed with `u` (e.g. `scheme_color` → `uSchemeColor`)

GLSL type mapping per property type:

| Property type | GLSL uniform type |
|---|---|
| `color` | `uniform vec3` (RGB, 0.0–1.0) |
| `slider` | `uniform float` |
| `toggle` | `uniform float` (0.0 = off, 1.0 = on — avoids GLSL ES 1.0 bool issues) |
| `select` | `uniform int` (index into `options` array) |
| `text` | not injected as uniform |

### Converted Wallpaper Engine scenes

Layered scenes produced by the Wallpaper Engine converter use two extra fields:

- `scene_size` (top level, `[w, h]`): the authored size of the scene's
  coordinate space. The scene covers the screen at this aspect ratio, cropping
  the excess, instead of being stretched to the screen.
- `property_scripts` (on a shader layer or one of its `passes`): property key →
  SceneScript source. The property's default is its starting value; each frame
  the script's `update(value)` returns the new value (`init(value)` runs once
  first). Colours are passed as `Vec3` (0–1), toggles as booleans. Scripts get a
  subset of Wallpaper Engine's API: `engine` (`timeOfDay`, `frametime`,
  `runtime`, `registerAudioBuffers`, timers), `WEMath`, `WEColor`, `Vec2`/`Vec3`,
  `createScriptProperties` and a page-wide `shared` object. Layer access
  (`thisScene.getLayer`, `thisLayer`) is stubbed, so a script that depends on it
  keeps its value. A script that throws is stopped and its property keeps its
  last value.
- `property_animations` (on a shader layer or pass): property key → keyframe
  track; `opacity_animation` (on a layer): a one-channel track for `opacity`.
  A track is `{fps, length, mode, wrap, channels}`: `length` is in frames,
  `mode` is `single` (play once and hold), `loop` or `mirror` (ping-pong),
  `wrap` (loop only) interpolates from the last keyframe back to the first,
  and `channels` holds one keyframe list per component (three for a colour,
  0–1). A keyframe is `{frame, value, back?, front?}`; the optional handles are
  `[frames, value]` offsets, and a segment is a cubic Bézier through them, or a
  straight line where both are absent. Animations apply before scripts, so a
  script sees the animated value.

---

## Runtime Injected APIs

### `window.MuralConfig`

Injected at document start before the entry file loads for `web` wallpapers (and by generated harnesses for `shader` and `scene` wallpapers).

```typescript
interface MuralConfig {
  // Current property values keyed by property name
  properties: Record<string, string | number | boolean>;

  // Register a callback for live property updates from the app UI.
  // Returns an unsubscribe function.
  onPropertyChange(
    name: string,
    callback: (value: string | number | boolean) => void
  ): () => void;
}
```

Example usage in a web wallpaper:

```javascript
const color = window.MuralConfig.properties.scheme_color; // "#c8aa6e"
const speed = window.MuralConfig.properties.speed;        // 1.0

const unsub = window.MuralConfig.onPropertyChange('speed', (v) => {
  animationSpeed = v;
});
```

### `window.MuralAudio`

Available from document start for web wallpapers (and in generated harnesses). When `audio: true` in `mural.json`, it is updated about every 33ms; otherwise its initial zero values remain. Web wallpapers read these values directly in their animation loop — no subscription needed. Set `MURAL_AUDIO_SOURCE` to a PipeWire/PulseAudio monitor-source name to override automatic default-sink monitor selection.

```typescript
interface MuralAudio {
  enabled: boolean;       // true when audio capture is active
  gain: 'auto' | 'fixed'; // scaling applied to the fields below (manifest audio_gain)
  bass: number;           // 0.0–1.0  energy 20–250 Hz
  mid: number;            // 0.0–1.0  energy 250–4000 Hz
  high: number;           // 0.0–1.0  energy 4000–20000 Hz
  amplitude: number;      // 0.0–1.0  overall RMS amplitude
  bands: number[];        // 32 log-spaced bands, each 0.0–1.0, index 0 = lowest freq
  raw: {                  // the same levels at fixed gain, whatever `gain` is
    bass: number; mid: number; high: number; amplitude: number; bands: number[];
  };
}
```

#### Audio gain

Capture reads the default output's monitor, which carries the *digital*
level: with the system volume low and an amplifier turned up, music can sit at
a few percent of full scale. So by default (`"audio_gain": "auto"`) the runtime
normalises each level against its own recent peak (instant attack, ~4 s
half-life decay): a song's loud hits reach ~0.9 regardless of volume, quiet
passages scale up within a few seconds, and digital silence stays at 0.
`bass`, `mid`, `high` and `amplitude` are normalised independently; the 32
`bands` share one gain so the spectrum keeps its shape.

Write wallpapers against the auto-gain levels: treat ~0.9 as "a loud beat" and
use a per-wallpaper sensitivity property for taste, not to compensate for
volume. Set `"audio_gain": "fixed"` if the visual should track the actual
loudness (e.g. fade out when the user turns the volume down); `raw` carries
those fixed-gain levels in either mode.

### `window.MuralMedia`

Available from document start for web wallpapers (and in generated harnesses). When `media: true` in `mural.json`, it exposes the currently-playing track from the system media player (MPRIS over D-Bus), its album art, and synced lyrics (fetched from [LRCLIB](https://lrclib.net) on track change). Metadata refreshes ~4×/sec; `position` is extrapolated between polls so lyric-line sync stays smooth. A `muralmediachange` event fires on `window` when the track changes.

```typescript
interface MuralMedia {
  playing: boolean;
  title: string;
  artist: string;
  album: string;
  artUrl: string;     // album art URL (https or file://); "" if none
  trackId: string;
  position: number;   // seconds (extrapolated)
  duration: number;   // seconds
  hasLyrics: boolean;
  lyrics: {
    lines: { t: number; text: string }[]; // all timed lines, sorted; [] if none
    index: number;                        // index of the current line, or -1
    current: string;                      // text of the current line, or ""
  };
}
```

Example (web wallpaper):

```javascript
const m = window.MuralMedia;
albumImg.src = m.artUrl;
nowPlaying.textContent = `${m.artist} — ${m.title}`;
lyricEl.textContent = m.lyrics.current; // updates as the song plays
```

For web/scene wallpapers the artwork can be shown directly via an `<img src={m.artUrl}>`. GLSL shaders receive the same artwork as a texture: the runtime loads `artUrl` into `iAlbumArt` (a `sampler2D`) and sets `iAlbumArtReady` to `1.0` once it decodes. Remote artwork (e.g. the Spotify CDN) is fetched CORS-clean so it is texture-uploadable; gate sampling on `iAlbumArtReady` since the texture is a transparent 1×1 pixel until the first track loads.

```glsl
vec3 col = base;
if (iAlbumArtReady > 0.5) {
    col = mix(col, texture(iAlbumArt, uv).rgb, 0.5);
}
```

---

## GLSL Shader Contract

The runtime prepends the following declarations to the user's shader source before compilation. The user must **not** redeclare these.

```glsl
#version 300 es
precision highp float;

// Time and viewport — always available
uniform float iTime;           // seconds elapsed since wallpaper started
uniform float iTimeDelta;      // seconds since the previous frame
uniform float iFrame;          // frames rendered so far (0 on the first)
uniform vec2  iResolution;     // size in pixels of the target being drawn
uniform vec2  iScreenResolution; // viewport size in pixels, in every pass
uniform vec2  iMouse;          // mouse position in pixels (0,0 = bottom-left)
uniform vec3  iClick;          // last mouse press: xy in pixels from the bottom-left, z = iTime then (-1 before any)
uniform vec4  iDrag;           // while the left button is held: xy pointer now, zw pointer a frame ago (pixels from the bottom-left); all -1 otherwise
uniform vec4  iDate;           // local date and time: year, month (0-11), day, seconds since midnight

// Audio — only bound when audio: true; otherwise zero
uniform float iAudioBass;      // 0.0–1.0
uniform float iAudioMid;       // 0.0–1.0
uniform float iAudioHigh;      // 0.0–1.0
uniform float iAudioAmplitude; // 0.0–1.0
uniform float iAudioBands[32]; // full FFT, index 0 = lowest frequency

// Now-playing media — only meaningful when media: true; otherwise zero
uniform float iMediaPlaying;   // 1.0 while a track is playing, else 0.0
uniform float iTrackPosition;  // playback position in seconds
uniform float iTrackProgress;  // position / duration, 0.0–1.0
uniform sampler2D iAlbumArt;   // current album artwork (RGBA, y-up)
uniform float iAlbumArtReady;  // 1.0 once artwork has loaded, else 0.0
uniform vec2  iAlbumArtSize;   // artwork dimensions in pixels (0 until loaded)

// Property uniforms are appended here automatically from mural.json
// e.g.:  uniform vec3  uSchemeColor;
//        uniform float uSpeed;

out vec4 fragColor;
```

The user provides only the `main()` function:

```glsl
void main() {
    vec2 uv = gl_FragCoord.xy / iResolution;
    fragColor = vec4(uv, sin(iTime * uSpeed) * 0.5 + 0.5, 1.0);
}
```

### Buffers

A fragment shader is a formula of position and time; it cannot remember
anything. Buffers give it memory. Each entry in the top-level `buffers` list is
another fragment shader that renders into a texture instead of the screen, and
that texture keeps its contents from one frame to the next.

`@json
"buffers": [
  { "name": "state", "entry": "state.glsl", "size": [64, 1], "float": true },
  { "name": "trail", "entry": "trail.glsl", "scale": 0.5, "linear": true }
]
`@

| Field | Type | Default | Description |
|---|---|---|---|
| `name` | string | — | GLSL identifier the texture is sampled by |
| `entry` | string | — | Fragment shader file, relative to the wallpaper directory |
| `size` | `[w, h]` | — | Fixed size in pixels (up to 8192) |
| `scale` | number | `1` | Fraction of the screen size, when `size` is absent |
| `float` | bool | `false` | 32-bit float channels, for values outside 0–1; falls back to 8-bit where the GPU cannot render to float |
| `linear` | bool | `false` | Linear instead of nearest sampling |

Every pass, buffers and entry shader alike, gets the same declarations as
above, the property uniforms, and for each buffer:

`@glsl
uniform highp sampler2D state; // the buffer's texture (highp, so float buffers keep full precision)
uniform vec2      stateSize;  // its size in pixels
`@

Each frame the buffers render in list order, then the entry shader renders to
the screen. A buffer that samples itself, or a buffer listed after it, reads
what was drawn on the previous frame; sampling one listed before it reads this
frame's result. A buffer starts as zeros, and a `scale` buffer starts over when
the screen is resized. `iResolution` is the size of the target being drawn, so
`gl_FragCoord.xy / iResolution` covers a buffer exactly as it covers the screen.

A buffer that integrates a position from its own previous value:

`@glsl
void main() {
    vec4 p = texelFetch(state, ivec2(gl_FragCoord.xy), 0);   // last frame
    if (iFrame < 1.0) p = vec4(0.5, 0.5, 0.1, 0.07);          // xy, velocity
    p.xy = fract(p.xy + p.zw * iTimeDelta);
    fragColor = p;
}
`@

Buffers need WebGL 2, which the runtime provides; without it they are ignored
and an error is logged.

---

## mural-runtime IPC Protocol

The standalone process uses `$XDG_RUNTIME_DIR/mural-{pid}.sock`; when launched by the Mural app it is given the fixed `$XDG_RUNTIME_DIR/mural-runtime.sock` path. Messages are newline-delimited JSON. Each request receives one response.

**App → Runtime:**
```json
{ "cmd": "set_property", "name": "speed", "value": 2.0 }
{ "cmd": "set_audio", "bass": 0.3, "mid": 0.5, "high": 0.2, "amplitude": 0.4, "bands": [0.0] }
{ "cmd": "set_paused", "paused": true }
{ "cmd": "reload" }
{ "cmd": "stop" }
{ "cmd": "ping" }
```

**Runtime → App:**
```json
{ "ok": true }
{ "ok": false, "error": "description" }
```

---

## Preview Generation

If `preview` is absent from `mural.json` or the referenced file does not exist, the runtime generates a preview automatically on first launch:

1. Render the wallpaper in an offscreen WebView at 1280×720
2. Capture a screenshot after a 2-second stabilisation delay
3. Write the image to `preview.jpg` in the wallpaper directory (JPEG, quality 90)

This happens once; subsequent launches use the cached file.

---

## Source Identification

Wallpapers in the Mural library carry a `source` field:

| Value | Meaning |
|---|---|
| `steam_workshop` | Downloaded from Steam Workshop via SteamCMD |
| `mural_created` | Created in the Mural in-app editor |
| `mural_store` | Downloaded from the Mural community store |

The `workshop_id` field stores a Steam item ID for `steam_workshop` sources and a UUID v4 for all other sources.

---

## Compatibility Notes

- The `project.json` format used by linux-wallpaperengine is **not** the Mural format. Mural can launch `project.json` wallpapers via linux-wallpaperengine but does not parse them as Mural native wallpapers.
- A directory containing both `mural.json` and `project.json` is treated as a Mural native wallpaper. `project.json` is ignored.
- A `scene` type in `mural.json` must produce a clear unsupported error in the current runtime.
