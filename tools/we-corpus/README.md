# we-corpus: lwe vs Wallpaper Engine comparison

`we_corpus.py` renders the same Workshop wallpapers with linux-wallpaperengine
(lwe) and with the real Wallpaper Engine through
[wallpiper](https://github.com/ejalxndr/wallpiper). It grabs one frame of each
and writes an HTML report that shows them beside the author's preview. It also
converts each wallpaper with Mural's own converter and renders the result, so
every conversion gets scored against the real Wallpaper Engine. This is the
evidence base both for routing wallpapers to wallpiper and for prioritising
converter fixes.

```bash
# 1. Pick a stratified corpus from the local Workshop content dir
#    (default 24 scene / 6 video / 8 web / 2 other; mature-tagged items skipped).
just we-corpus select

# 2. Convert with the app's converter (build it first:
#    cd src-tauri && cargo build --release --bin we_convert).
just we-corpus convert --we-convert <target>/release/we_convert

# 3. Render it. Must run inside a Wayland session wallpiper has a portal for,
#    ideally a throwaway headless sway (e.g. a Ward private display), never
#    the desktop you are using: both renderers take over the first output.
WALLPIPER_PROTON_BIN=~/.local/share/Steam/compatibilitytools.d/GE-Proton11-5/proton \
  just we-corpus run --wallpiper-dir /path/to/wallpiper/build/release \
                     --lwe-preload /opt/linux-wallpaperengine/libcef.so \
                     --mural-runtime <target>/release/mural-runtime

# 4. Metrics + report (add --inline for a single self-contained file).
just we-corpus report
```

Output goes to `/tmp/we-corpus` (`--out` to change). `run` can be repeated
with `--only-type web`, `--skip-lwe`, `--skip-mural` or `--skip-wallpiper` and
merges into the existing `results.json`.

Requirements: Python 3 with Pillow, `grim`, `ffmpeg`, `swaymsg`,
linux-wallpaperengine, and a wallpiper build with the matching portal.

## How it measures

- Both renderers are screen-grabbed with `grim` after a fixed settle time
  (8 s, 15 s for web). lwe's own `--screenshot` fires before web pages load,
  and `wallpiperctl capture` returns some frames upside down.
- One `wallpiperd` serves the whole run. Every `wallpiperctl` call gets the
  daemon's exact environment (a different `WALLPIPER_*` env resolves a
  different Proton and fails). After each `set` the tool waits for the screen
  to change; if it never does, it restarts the daemon once and records that.
- Converted wallpapers render with mural-runtime (scene/web/shader) or mpv
  (video), as Mural does. `MURAL_RUNTIME_CONSOLE=1` makes mural-runtime print
  the page console; the report lists each shader compile failure with the
  offending source lines.
- Verdicts are heuristics: `lwe-fail` (no frame), `lwe-blank` (flat frame
  where Wallpaper Engine's is not), `diverges` (normalised cross-correlation
  of the two frames < 0.5), `match`. Animated wallpapers differ by timing, so
  read the images, not just the badge.

## Known results (2026-11, headless sway 1280×800, lwe-git r643)

- lwe aborts on every web wallpaper (`close symbol missing` from its bundled
  CEF) unless `libcef.so` is preloaded. Mural now preloads it for Workshop
  web wallpapers (`MURAL_LWE_CEF_PRELOAD` overrides; set it empty to disable).
- Wallpaper Engine web wallpapers were black under wallpiper because the
  install had a stale 32-bit `bin/libcef.dll`. Wallpaper Engine's launcher
  syncs `distribution/` into place, but wallpiper starts `wallpaper64.exe`
  directly and (as released) only copies *missing* files. With outdated
  files replaced, all 8 render. Mural's wallpiper check in Settings flags
  this ("Wallpaper Engine install state"), along with an undismissed
  welcome dialog (it opens over the desktop) and safe mode.
- About a third of scene/video wallpapers show lwe defects (black frame,
  missing clock/text layers, streaks, wrong effects). Wallpaper Engine renders
  them correctly.
- Mural conversion vs Wallpaper Engine: 21 match, 14 diverge, 2 blank and
  3 not converted out of 40. Six fail shader compilation: dropped
  vertex-stage varyings (4), WE's lenient typing (`pow(vec4, float)`,
  int/float mixing, `const` from `texture2D`) and a stray `uniform;`. Five
  render wrongly without any error.
- After the converter fixes in e0bb1f4/ebdafd3 (vertex-shader inlining, the
  type-aware conversion pass, presets, package names): 40/40 convert, and
  shader compile failures across the whole local library fell from 266 to 69
  of 3630 (`cargo test --release validate_shaders -- --ignored`). The
  wallpapers that now compile still mostly render wrongly, so the remaining
  gaps are blending, colour and composition.
- Bisection (`we_bisect.py`, below) then found scene-geometry bugs: object
  `size` ignored, no scene-level aspect, Y axis flipped, rotation units
  (radians passed as degrees). Fixed in fa6e4f0: 27/40 match, mean scene
  similarity 0.51 → 0.67.

- Further bisects (colour-texture formats, particle alpha, material
  uniforms without a `g_` prefix, hidden objects' effects, dotted texture
  names): 31/40 match, mean scene similarity 0.79.

- Vertex-shader material uniforms, particle object scale/rate, TEXB0004
  textures: 32/40 match, mean scene similarity 0.85. What remains in scenes
  is mostly SceneScript (e.g. time-of-day driven shader values).

- SceneScript shader values (2feed79): mean scene similarity 0.85. Scenes
  driven by the time of day (`engine.timeOfDay`) only compare fairly against
  a Wallpaper Engine capture taken in the same part of the day; re-run the
  wallpiper pass when in doubt (the capture time is the PNG's mtime).

## Bisecting one wallpaper

`we_bisect.py` finds the layer (or effect) where a conversion stops matching:

```bash
./we_bisect.py --out /tmp/we-bisect/<id> build <id>                 # first k objects
./we_bisect.py --out /tmp/we-bisect/<id> build <id> --effects-of 13 # one object's effects
./we_bisect.py --out /tmp/we-bisect/<id> run --wallpiper-dir ... \
    --we-convert <target>/release/we_convert --mural-runtime <target>/release/mural-runtime
./we_bisect.py --out /tmp/we-bisect/<id> report
```

Variants toggle `visible` in a repacked copy of scene.pkg (`wepkg.py`).
The report lists Mural-vs-WE similarity per variant and how much each step
changed either renderer: a step that barely changes Wallpaper Engine but
changes Mural a lot is the culprit. Single frames of animated wallpapers vary
by about ±0.1 between runs.

## Capture hygiene

Every capture is the whole display, so anything else on it is in the frame.
An interrupted WE run can leave Wine's helpers running (`explorer.exe`,
`tabtip.exe`, `services.exe`, ...); `tabtip.exe` keeps a 160×50 window in the
middle of the screen, which then appears in every later capture, WE's and
Mural's alike. It cost one full re-render, where scores fell by about 0.1
across the board. Before a run, kill the Wine processes that belong to this
display, not only `wallpaper64.exe` and `wineserver`, and check that the
display has no windows.
