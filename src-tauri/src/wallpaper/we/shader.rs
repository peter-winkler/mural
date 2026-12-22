//! Converts Wallpaper Engine GLSL fragment shaders to Mural-compatible GLSL.
//!
//! ## Conventions mapped
//!
//! | WE                              | Mural                      |
//! |---------------------------------|----------------------------|
//! | `uniform sampler2D g_TextureN;` | removed (harness provides) |
//! | `g_TextureN`                    | `iChannelN`                |
//! | `g_Time`                        | `iTime`                    |
//! | `g_Resolution`                  | `iResolution`              |
//! | `varying vec* v_TexCoord*;`     | removed                    |
//! | `v_TexCoord.xy`                 | `vUv`                      |
//! | `v_TexCoord` (bare/other)       | `vUv`                      |
//! | `texSample2D(s, uv)`            | `texture2D(s, uv)`         |
//! | `texSample2DLod(s, uv, lod)`    | `texture2DLod(s, uv, lod)` |
//! | `CAST4(x)` / `CAST3` / `CAST2` | `vec4(x)` etc.             |
//! | `// [COMBO] {...}`              | removed, defaults used     |
//! | `#if COMBO == N`                | evaluated with defaults    |
//! | `#include "..."`               | removed                    |
//! | `uniform T g_Prop; // {JSON}`  | extracted as PropertyDef   |

use std::collections::HashMap;

use glsl::syntax::{BinaryOp, Expr, FunIdentifier, TranslationUnit};
use glsl::visitor::{HostMut, Visit, VisitorMut};
use regex::Regex;
use serde_json::Value as JsonValue;

use crate::wallpaper::manifest::PropertyDef;

// ── Public API ────────────────────────────────────────────────────────────────

/// Convert a WE fragment shader to Mural-compatible GLSL.
///
/// Returns `(converted_source, extracted_properties, remaining_issues)`.
pub fn convert_we_glsl(src: &str) -> (String, HashMap<String, PropertyDef>, Vec<String>) {
    convert_we_glsl_ctx(src, &WeGlslContext::default())
}

/// Scene-level context applied on top of the GLSL source's own defaults.
#[derive(Default)]
pub struct WeGlslContext {
    /// Combo overrides from scene.json (merged on top of `[COMBO]` defaults).
    pub combo_overrides: HashMap<String, i64>,
    /// `constantshadervalues` from the scene pass, keyed by the `"material"` name.
    pub const_shader_values: HashMap<String, serde_json::Value>,
    /// Texture slots (0-indexed) that have a non-null texture assigned in the scene pass.
    pub assigned_slots: Vec<bool>,
    /// Directory containing the shader source file — used for `#include` resolution.
    /// When `None`, only bundled fallback headers are available.
    pub base_dir: Option<std::path::PathBuf>,
    /// Raw source of the matching vertex shader (`shaders/{stem}.vert`), if any.
    /// Used to reconstruct array-varying tap coordinates (`varying vec2 v_X[N]`)
    /// that WE blur/bloom/downsample shaders compute per-vertex.
    pub vertex_src: Option<String>,
}

/// Convert with scene-level context (combo overrides + property defaults).
// Property ranges copied from Wallpaper Engine (6.2832, ±3.14159) stay as
// written rather than becoming TAU/PI.
#[allow(clippy::approx_constant)]
pub fn convert_we_glsl_ctx(
    src: &str,
    ctx: &WeGlslContext,
) -> (String, HashMap<String, PropertyDef>, Vec<String>) {
    let mut issues: Vec<String> = Vec::new();

    // 0. Resolve #include directives before any other processing.
    let assets_dir = super::assets::find_we_assets_dir();
    let base_dir = ctx
        .base_dir
        .as_deref()
        .unwrap_or_else(|| std::path::Path::new("."));
    let (src, include_warnings) =
        super::assets::resolve_includes(src, base_dir, assets_dir.as_deref());
    issues.extend(include_warnings);
    let src = src.as_str();

    // 1. Parse COMBO defaults from annotation comments
    let mut combos = parse_combo_defaults(src);
    // A permutation used by the fragment may be declared only by its paired
    // vertex shader (e.g. the number of rays in Shine). Keep fragment defaults
    // on conflicts; explicit scene values are applied below.
    if let Some(vertex) = ctx.vertex_src.as_deref() {
        for (name, default) in parse_combo_defaults(vertex) {
            combos.entry(name).or_insert(default);
        }
    }

    // Derive texture-presence combos
    derive_texture_combos(src, &ctx.assigned_slots, &mut combos);

    // Merge explicit scene combo overrides (highest priority).
    for (k, v) in &ctx.combo_overrides {
        combos.insert(k.clone(), *v);
    }

    invert_lut_flip_y(&mut combos);

    // 2. Evaluate `#if/#ifdef/#ifndef/#elif/#else/#endif` using those defaults
    let src = evaluate_preprocessor(src, &combos);
    // WE's built-in effects/transform applies its authored transform to the UV
    // varying in MODE 0. Preserve that exact vertex-side convention before the
    // ordinary v_TexCoord -> vUv fallback discards it.
    let src = apply_builtin_transform_uv(src, ctx, &combos);
    // Inline the effect's vertex shader so its varyings (v_TexCoordMask,
    // v_Cycles, …) are computed per pixel with their real types and values,
    // instead of falling back to the static stubs in the preamble.
    let src = match ctx
        .vertex_src
        .as_deref()
        .and_then(|v| inline_vertex_varyings(&src, v, &combos))
    {
        Some((merged, names)) => {
            if !names.is_empty() {
                issues.push(format!(
                    "vertex shader inlined for varyings: {}",
                    names.join(", ")
                ));
            }
            merged
        }
        None => src,
    };
    // Remove duplicate function definitions that survive from multiple includes
    // of different files that define the same helpers (e.g. blurl3a).
    // Strip illegal `const` return qualifiers from function definitions
    // (`const float foo(...)` → `float foo(...)`). GLSL ES forbids qualifiers on
    // function returns; this also exposes the real return type so the dedup /
    // built-in-redefinition passes below can see the function.
    let src = strip_const_function_returns(&src);
    let src = deduplicate_glsl_functions(&src);
    let src = src.as_str();

    // Detect array varyings (WE blur/bloom/downsample tap arrays:
    // `varying vec2 v_TexCoord[N];`). These are computed per-vertex; the bare
    // `v_TexCoord`→`vUv` remap would break `v_TexCoord[i]` into the scalar
    // `vUv[i]`, so we keep the name and reconstruct the array in main() instead.
    let array_varyings = detect_array_varyings(src);
    let skip_texcoord_remap = array_varyings.iter().any(|(n, _, _)| n == "v_TexCoord");
    // The tap-coord statements copied from the vertex shader may read its own
    // material uniforms (edgedetection's g_DetectionSize): declare them here so
    // they are extracted like the fragment's.
    let with_vertex_uniforms;
    let src = match ctx
        .vertex_src
        .as_deref()
        .filter(|_| !array_varyings.is_empty())
    {
        Some(v) => {
            let extra = vertex_material_uniforms(v, src);
            if extra.is_empty() {
                src
            } else {
                with_vertex_uniforms = format!("{extra}{src}");
                with_vertex_uniforms.as_str()
            }
        }
        None => src,
    };

    // 3. Process line-by-line: skip known WE-only lines, remap identifiers
    let mut out: Vec<String> = Vec::new();
    let mut extracted_props: HashMap<String, PropertyDef> = HashMap::new();
    let mut property_uniform_types: Vec<(String, String)> = Vec::new();
    let mut baked_names: std::collections::HashSet<String> = std::collections::HashSet::new();
    // Engine globals WE declares as arrays (`uniform vec3 g_LightsPosition[4];`):
    // a scalar default would make `g_LightsPosition[i]` a float (3011126896).
    let global_arrays: HashMap<String, (String, usize)> =
        Regex::new(r"(?m)^\s*uniform\s+(float|vec[234])\s+(g_\w+)\s*\[\s*(\d+)\s*\]")
            .unwrap()
            .captures_iter(src)
            .filter_map(|c| Some((c[2].to_string(), (c[1].to_string(), c[3].parse().ok()?))))
            .collect();
    // State for stripping functions that the preamble already provides.
    let mut skip_fn_depth: i32 = 0; // >0 = inside a function body being skipped
    let mut skip_fn_await_brace = false; // signature seen, waiting for opening {

    for line in src.lines() {
        let t = line.trim();

        // ── Strip preamble-provided definitions from inlined includes ────────
        // Skip rotateVec2 function body (preamble provides it).
        if skip_fn_depth > 0 || skip_fn_await_brace {
            if skip_fn_await_brace {
                if t.contains('{') {
                    skip_fn_await_brace = false;
                    skip_fn_depth = 1;
                }
            } else {
                for c in t.chars() {
                    match c {
                        '{' => skip_fn_depth += 1,
                        '}' => skip_fn_depth -= 1,
                        _ => {}
                    }
                }
                if skip_fn_depth <= 0 {
                    skip_fn_depth = 0;
                }
            }
            continue;
        }
        // Detect start of rotateVec2 function definition (not a call or comment).
        // Only a definition (`vec2 rotateVec2(`): a call such as
        // `d = rotateVec2(d, a);` used to match and swallow the rest of the file.
        if !t.starts_with("//") && Regex::new(r"^vec2\s+rotateVec2\s*\(").unwrap().is_match(t) {
            if t.contains('{') {
                skip_fn_depth = t.chars().filter(|&c| c == '{').count() as i32
                    - t.chars().filter(|&c| c == '}').count() as i32;
                if skip_fn_depth <= 0 {
                    skip_fn_depth = 0;
                }
            } else {
                skip_fn_await_brace = true;
            }
            continue;
        }
        // Strip redefinitions of the preamble's math constants (it provides
        // them under #ifndef guards, but WE includes redefine them
        // unconditionally, which the GLSL compiler treats as an error). Only
        // those names: 3235948233's own `M_PI_D2` must stay.
        if t.strip_prefix("#define ").is_some_and(|rest| {
            PREAMBLE_MATH_CONSTANTS.contains(&rest.split_whitespace().next().unwrap_or(""))
        }) {
            continue;
        }
        // ── End preamble-conflict stripping ──────────────────────────────────

        // Drop `// [COMBO]` annotation comments
        if t.starts_with("// [COMBO]") {
            continue;
        }
        // Drop `#include` directives (common.h helpers are inlined below)
        if t.starts_with("#include") {
            continue;
        }
        // Drop `precision` declarations (harness sets these)
        if t.starts_with("precision ") && t.ends_with(';') {
            continue;
        }
        // Drop WE uniform declarations that the harness provides
        if is_harness_uniform_decl(t) {
            continue;
        }
        // Drop WE varying declarations (harness provides `vUv`)
        if is_we_varying_decl(t) {
            continue;
        }
        // Extract annotated WE material uniforms as Mural properties
        match try_parse_material_uniform(t) {
            Some(MaterialUniformResult::Property(name, mat_key, prop)) => {
                let prop = if let Some(mat_key) = &mat_key {
                    if let Some(scene_val) = ctx.const_shader_values.get(mat_key) {
                        let scene_val = user_value_in_shader_units(t, scene_val);
                        apply_const_shader_value(prop, &scene_val)
                    } else {
                        prop
                    }
                } else {
                    prop
                };
                // The harness declares this uniform (typed by the property
                // kind); tell the type-fix pass, which only sees the body.
                if let Some(ty) = prop.glsl_type() {
                    property_uniform_types.push((name.clone(), ty.to_string()));
                }
                extracted_props.insert(name, prop);
                continue;
            }
            Some(MaterialUniformResult::BakedConst(ty, name, mat_key, default)) => {
                let scene_val = mat_key
                    .as_ref()
                    .and_then(|k| ctx.const_shader_values.get(k));
                // A scripted vector stays a uniform the harness's script
                // drives each frame (Ender Pikachu's tail: perspective points
                // computed from another layer's angles).
                if scene_val.is_some_and(|v| v.get("script").and_then(|s| s.as_str()).is_some()) {
                    let decl = baked_vector_decl(&ty, &name, &default, scene_val);
                    let n: usize = ty.trim_start_matches("vec").parse().unwrap_or(4);
                    let comps: Vec<f64> = decl
                        .split_once('(')
                        .map(|(_, r)| r.trim_end_matches(");"))
                        .unwrap_or("")
                        .split(',')
                        .filter_map(|x| x.trim().parse().ok())
                        .collect();
                    if comps.len() == n {
                        property_uniform_types.push((name.clone(), ty.clone()));
                        extracted_props.insert(
                            name.clone(),
                            PropertyDef::Vector {
                                label: name.clone(),
                                default: comps,
                                uniform: Some(name.clone()),
                            },
                        );
                        continue;
                    }
                }
                out.push(baked_vector_decl(&ty, &name, &default, scene_val));
                continue;
            }
            None => {}
        }

        // Bake WE engine-global uniforms that have no [MATERIAL] annotation.
        // Guard with baked_names so duplicate uniform declarations (from inlined
        // includes) don't emit the same variable twice.
        if let Some((replacement, name)) = try_infer_we_engine_global(line, ctx) {
            if !baked_names.contains(&name) {
                baked_names.insert(name);
                out.push(replacement);
            }
            continue;
        }

        out.push(remap_line(line, skip_texcoord_remap));
    }

    let mut body = out.join("\n");

    // Reconstruct array-varying tap coordinates inside main() (blur/bloom).
    if !array_varyings.is_empty() {
        body = inject_array_varying_init(&body, &array_varyings, ctx, &combos);
    }

    // Inject known WE engine-global variables for any g_* identifiers that appear
    // in the body but were never declared
    let inject_header = {
        let re_g = Regex::new(r"\bg_[A-Z]\w*").unwrap();
        // Matches any typed declaration of a variable, e.g. "vec2 g_Center" or "float g_Speed".
        let re_typed_decl =
            Regex::new(r"\b(?:float|vec[234]|mat[234]|int|uint|bool)\s+([a-zA-Z_]\w*)\b").unwrap();
        let used_in_body: std::collections::HashSet<String> = re_g
            .find_iter(&body)
            .map(|m| m.as_str().to_string())
            .collect();
        // Collect names already declared in the body (to avoid double-declaration
        // when a WE shader locally redefines a global like `vec4 g_Center = ...`).
        let declared_in_body: std::collections::HashSet<String> = re_typed_decl
            .captures_iter(&body)
            .map(|c| c[1].to_string())
            .collect();
        let mut h = String::new();
        for &(name, mat_key, glsl_type, defaults) in WE_KNOWN_GLOBALS {
            if used_in_body.contains(name)
                && !extracted_props.contains_key(name)
                && !baked_names.contains(name)
                && !declared_in_body.contains(name)
            {
                let mut components = resolve_components(mat_key, defaults, ctx);
                if let Some((ty, n)) = global_arrays.get(name) {
                    components.truncate(glsl_dim(ty));
                    let one = build_glsl_literal(ty, &components);
                    let all = vec![one; *n].join(", ");
                    h.push_str(&format!("{ty} {name}[{n}] = {ty}[{n}]({all});\n"));
                    baked_names.insert(name.to_string());
                    continue;
                }
                let init = build_glsl_literal(glsl_type, &components);
                h.push_str(&format!("{} {} = {};\n", glsl_type, name, init));
                baked_names.insert(name.to_string());
            }
        }
        // Mark g_AudioSpectrum* as handled (zero from harness is acceptable)
        for m in re_g.find_iter(&body) {
            let n = m.as_str();
            if n.starts_with("g_AudioSpectrum") {
                baked_names.insert(n.to_string());
            }
        }
        h
    };

    // Fix GLSL ES 1.00 strict int/float type mismatches.
    // COMBO constants become `#define NAME <int>` only after this pass, so give
    // the type fixer their type now (2801953171: `float * RESOLUTION`).
    let mut typed_globals = property_uniform_types.clone();
    for name in combos.keys() {
        if !typed_globals.iter().any(|(n, _)| n == name) {
            typed_globals.push((name.clone(), "int".to_string()));
        }
    }
    // Object-like macros built from a vector constructor have that type, so
    // the type fixer can truncate `float t = exp(-d * colorScatter)` the way
    // HLSL does (3011126896: `#define colorScatter (vec3(...) * u_k)`).
    let re_vec_macro =
        Regex::new(r"(?m)^\s*#define\s+(\w+)\s+\(*\s*(vec[234])\s*\(").unwrap();
    for c in re_vec_macro.captures_iter(&body) {
        if !typed_globals.iter().any(|(n, _)| n == &c[1]) {
            typed_globals.push((c[1].to_string(), c[2].to_string()));
        }
    }
    let body = match try_ast_int_float_fix(&body, &typed_globals) {
        Some(ast_fixed) => fix_int_float_arithmetic(&ast_fixed),
        None => fix_int_float_arithmetic(&body),
    };
    // Wrap typed `int` variables in float() casts when they appear in mixed
    // arithmetic — the AST fixer handles most cases but misses some patterns.
    let body = fix_int_variable_casts(&body);

    // Fix GLSL ES 1.00 for-loop conditions: compound `&&`/`||` are not allowed.
    let body = fix_compound_for_conditions(&body);

    // Inject #define constants for all COMBO defaults
    let mut combo_defs = String::new();
    if !combos.is_empty() {
        combo_defs.push_str("// COMBO constants (defaults):\n");
        let mut sorted: Vec<_> = combos.iter().collect();
        sorted.sort_by_key(|(k, _)| k.as_str());
        for (name, val) in sorted {
            combo_defs.push_str(&format!("#define {} {}\n", name, val));
        }
        combo_defs.push('\n');
    }

    let body = demote_uniform_global_consts(&body);
    let body = brace_array_initializers_to_constructors(&body);
    let body = return_from_empty_functions(&body);
    let body = writable_uv(&body);
    let mut result = format!(
        "{}\n{}{}{}",
        WE_COMPAT_PREAMBLE, combo_defs, inject_header, body
    );

    // Upgrade v_TexCoordRipple stub to a proper computed function
    if uses_word(&body, "v_TexCoordRipple") {
        let ripple_uniforms: &[(&str, &str, &str, f64, f64, f64)] = &[
            (
                "g_AnimationSpeed",
                "animationspeed",
                "ui_editor_properties_animation_speed",
                0.15,
                0.0,
                0.5,
            ),
            (
                "g_Scale",
                "scale",
                "ui_editor_properties_ripple_scale",
                1.0,
                0.0,
                10.0,
            ),
            (
                "g_ScrollSpeed",
                "scrollspeed",
                "ui_editor_properties_scroll_speed",
                0.0,
                0.0,
                0.5,
            ),
            (
                "g_Direction",
                "scrolldirection",
                "ui_editor_properties_scroll_direction",
                0.0,
                0.0,
                6.2832,
            ),
            (
                "g_Ratio",
                "ratio",
                "ui_editor_properties_ratio",
                1.0,
                0.0,
                10.0,
            ),
        ];
        for &(uname, short_key, long_key, default, min, max) in ripple_uniforms {
            if !extracted_props.contains_key(uname) {
                let val = ctx
                    .const_shader_values
                    .get(short_key)
                    .or_else(|| ctx.const_shader_values.get(long_key))
                    .and_then(|v| v.as_f64())
                    .unwrap_or(default);
                let re_decl = Regex::new(&format!(
                    r"(?m)^[ \t]*(?:uniform[ \t]+)?\S+[ \t]+{uname}(?:[ \t]*=[^;]+)?[ \t]*;[ \t]*\n?"
                )).unwrap();
                result = re_decl.replace_all(&result, "").into_owned();
                extracted_props.insert(
                    uname.to_string(),
                    PropertyDef::Slider {
                        label: uname.to_string(),
                        default: val,
                        min,
                        max,
                        step: None,
                        uniform: Some(uname.to_string()),
                    },
                );
            }
        }

        result = result.replace(
            "#define v_TexCoordRipple     vec4(vUv, vUv)",
            r"// v_TexCoordRipple: computed from WE waterripple vertex shader formula
vec4 _we_ripple_uv() {
    vec2 _c1 = vUv;
    vec2 _c2 = vUv * 1.333;
    vec2 _scr = rotateVec2(vec2(0.0, 1.0), g_Direction)
                * g_ScrollSpeed * g_ScrollSpeed * iTime;
    vec4 _r;
    _r.xy = _c1 + iTime * g_AnimationSpeed * g_AnimationSpeed + _scr;
    _r.zw = _c2 - iTime * g_AnimationSpeed * g_AnimationSpeed + _scr;
    _r *= g_Scale;
    float _rta = iResolution.x / iResolution.y;
    _r.xz *= _rta;
    _r.yw *= g_Ratio;
    // fract() tiles the coordinates within [0,1] so the normal map repeats
    // across the full screen regardless of CLAMP_TO_EDGE texture wrapping.
    return fract(_r);
}
#define v_TexCoordRipple (_we_ripple_uv())",
        );
    }

    // 4. Detect remaining WE-specific patterns in non-comment code
    let code: String = result
        .lines()
        .filter(|l| !l.trim().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");

    let prop_names: std::collections::HashSet<&str> =
        extracted_props.keys().map(|s| s.as_str()).collect();
    let re_g = Regex::new(r"\bg_[A-Z]\w*").unwrap();
    let unhandled: std::collections::BTreeSet<String> = re_g
        .find_iter(&code)
        .map(|m| m.as_str().to_string())
        .filter(|name| !prop_names.contains(name.as_str()) && !baked_names.contains(name))
        .collect();
    if !unhandled.is_empty() {
        issues.push(format!(
            "Remaining g_* uniforms ({}) — check if they need manual mapping",
            unhandled.into_iter().collect::<Vec<_>>().join(", ")
        ));
    }

    // Upgrade v_Direction stub when the shader uses it
    if uses_word(&body, "v_Direction") {
        extracted_props
            .entry("g_Direction".to_string())
            .or_insert_with(|| {
                let default = ctx
                    .const_shader_values
                    .get("direction")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0);
                PropertyDef::Slider {
                    label: "Direction".to_string(),
                    default,
                    min: -3.14159,
                    max: 3.14159,
                    step: Some(0.01),
                    uniform: Some("g_Direction".to_string()),
                }
            });
        result = result.replace(
            "#define v_Direction          vec2(0.0, -1.0)",
            "// v_Direction: y-up conversion — rotateVec2((0,1),-a)=(sin(a),cos(a));\n\
             // offset=(cos(a),-sin(a)) gives upward apparent shift matching WE.\n\
             #define v_Direction (rotateVec2(vec2(0.0, 1.0), -g_Direction))",
        );
    }

    // Foliage sway: v_Params stub fix
    let has_g_strength =
        result.contains("g_Strength") || extracted_props.contains_key("g_Strength");
    if uses_word(&body, "v_Params") && has_g_strength {
        result = result.replace(
            "#define v_Params             vec4(0.5, 0.5, 0.5, 0.5)",
            "// v_Params for foliage sway: .z = amplitude scale\n\
             // WE uses g_Strength^2*0.005 on vertex meshes; we boost 30x for fullscreen-quad UV displacement\n\
             #define v_Params vec4(vUv.x, vUv.y, g_Strength * g_Strength * 0.03, 0.0)",
        );
    }
    if uses_word(&body, "v_TexCoordNoise") && has_g_strength {
        let noise_scale = ctx
            .const_shader_values
            .get("scale")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.05);
        let preamble_end =
            "// ─────────────────────────────────────────────────────────────────────────────\n";
        result = result.replace(
            preamble_end,
            &format!("{preamble_end}// Foliage sway noise UV scale (WE vertex g_NoiseScale)\nfloat g_NoiseScale = {noise_scale:.9};\n"),
        );
        result = result.replace(
            "#define v_TexCoordNoise      vec4(vUv, vUv)",
            "// v_TexCoordNoise: .xy scaled noise lookup, .zw direction weights\n\
             #define v_TexCoordNoise vec4(vUv * g_NoiseScale, vec2(1.0, 0.5))",
        );
    }

    // If the shader body defines its own ApplyBlending function (from WE
    // common_blending.h), the preamble macro `#define ApplyBlending(m,b,o,a)
    // WE_ApplyBlending(m,b,o,a)` will expand the function definition into a
    // second WE_ApplyBlending body, causing a "function already has a body" error.
    // Fix: insert `#undef ApplyBlending` immediately before the function definition
    // so the GLSL preprocessor treats it as a plain function definition.
    {
        let re_apply = Regex::new(r"(?m)^(vec3\s+ApplyBlending\s*\()").unwrap();
        if re_apply.is_match(&result) {
            result = re_apply
                .replace(&result, "#undef ApplyBlending\n$1")
                .into_owned();
        }
    }

    // WE flow-map shaders: negate flowMask.y after decode
    let flow_decode = "vec2 flowMask = (flowColors.rg-vec2(0.498, 0.498))*2.0;";
    if body.contains(flow_decode) {
        result = result.replace(
            flow_decode,
            "vec2 flowMask = (flowColors.rg-vec2(0.498, 0.498))*2.0;\n\
             flowMask.y = -flowMask.y; // WE y-down → y-up: invert flow direction y",
        );
    }

    // WE water ripple: the normal map's y points down the texture (WE's y-down
    // texcoords), so adding it as is to a y-up texCoord displaces the layer
    // the wrong way vertically. Measured on 2866924725 (Astroneon): flipping
    // it takes the full-period average from 0.82 to 0.95 against WE's
    // (same-renderer ceiling 0.97); flipping x instead stays at 0.84.
    // Substring, not word: an inlined vertex shader renames the varying to
    // `_we_v_TexCoordRipple`.
    if body.contains("v_TexCoordRipple") {
        let re_disp = Regex::new(r"texCoord\.xy\s*\+=\s*normal\.xy\s*\*").unwrap();
        result = re_disp
            .replace_all(&result, "texCoord.xy += vec2(normal.x, -normal.y)*")
            .into_owned();
    }

    // Gaussian blur direction fix: WE Gaussian blur shaders (e.g. godrays_gaussian) pass the
    // blur direction via v_TexCoord.zw from the vertex shader (texel step size, ~1/resolution).
    // Our remap blindly replaces v_TexCoord.zw → vUv, giving UV-range values as the direction
    // which spreads blur13a samples out to black edges, destroying the signal.
    // Detect this by checking if the pre-remap source used v_TexCoord.zw as a blur argument,
    // then fix the call in the output using the VERTICAL combo constant and the
    // input texture's size (WE: g_Scale / g_Texture0Resolution.zw), which is the
    // downscaled FBO's size for half/quarter-res effect chains, not the screen's.
    {
        let blur_zw_re = Regex::new(r"blur\w+\s*\([^)]*v_TexCoord\.zw").unwrap();
        if blur_zw_re.is_match(src) {
            let is_vertical = combos.get("VERTICAL").copied().unwrap_or(0) != 0;
            let blur_dir = if is_vertical {
                "vec2(0.0, 1.0/g_Texture0Resolution.y)"
            } else {
                "vec2(1.0/g_Texture0Resolution.x, 0.0)"
            };
            // Replace blur_func(vUv, vUv) → blur_func(vUv, <axis-aligned texel step>)
            let fix_re = Regex::new(r"(blur\w+\s*\(\s*vUv\s*,\s*)vUv(\s*\))").unwrap();
            result = fix_re
                .replace_all(&result, |caps: &regex::Captures| {
                    format!("{}{}{}", &caps[1], blur_dir, &caps[2])
                })
                .into_owned();
        }
    }

    // Check for WE-specific varyings that aren't covered by our preamble stubs
    let known_stubs = [
        "v_Scroll",
        "v_ParallaxOffset",
        "v_PixelCoord",
        "v_PixelSize",
        "v_Position",
        "v_Direction",
        "v_TexCoordClouds",
        "v_TexCoordRipple",
        "v_TexCoordPerspective",
        "v_TexCoordNoise",
        "v_NoiseTexCoord",
        "v_TexCoordFx",
        "v_TexCoordNitro",
        "v_TexCoordGlitch",
        "v_TexCoordVHSNoise",
        "v_TexCoordIris",
        "v_TexCoordSoftMask",
        "v_TexCoordKernel",
        "v_TexCoordOpacity",
        "v_TexCoordBase",
        "v_NoiseCoord",
        "v_ReflectedCoord",
        "v_PerspCoord",
        "v_RefractTexCoord",
        "v_CutUV",
        "v_PointerUV",
        "v_PointerUVLast",
        "v_PointDelta",
        "v_PointerScale",
        "v_Bounds",
        "v_Params",
        "v_Blend",
        "v_Cycles",
        "v_Pulse",
        "v_Damp",
        "v_Ratio",
        "v_Scale",
        "v_Size",
        "v_SizeMultiplier",
        "v_Magnitude",
        "v_Animate",
        "v_Offset",
        "v_Gamma",
        "v_Highlights",
        "v_Aperture",
        "v_StepSize",
        "v_Transform",
        "v_TexCoordGlitchBase",
        "v_ShiftAmount",
        "v_AudioPulse",
        "v_TexCoordMask",
        "v_ScreenCoord",
    ];
    if Regex::new(r"\bv_[A-Za-z]+\b")
        .unwrap()
        .find_iter(&code)
        .any(|m| !known_stubs.contains(&m.as_str()))
    {
        let found: std::collections::BTreeSet<_> = Regex::new(r"\bv_[A-Za-z]+\b")
            .unwrap()
            .find_iter(&code)
            .map(|m| m.as_str().to_string())
            .filter(|n| !known_stubs.contains(&n.as_str()))
            .collect();
        issues.push(format!(
            "Unknown WE varyings found ({}) — may need manual stubs",
            found.into_iter().collect::<Vec<_>>().join(", ")
        ));
    }

    if code.contains("common_blending") {
        issues.push(
            "common_blending.h reference remains — only ApplyBlending is provided by preamble"
                .to_string(),
        );
    }

    // Final dedup on the full assembled result (preamble + body). The preamble
    // defines helpers like blur13a; if the shader body also defines them (from
    // included files), deduplicate_glsl_functions needs to see both to remove
    // the body copy, since it ran earlier on the body alone.
    let result = deduplicate_glsl_functions(&result);

    (result, extracted_props, issues)
}

// ── Preamble ──────────────────────────────────────────────────────────────────

/// Math constants WE_COMPAT_PREAMBLE defines under `#ifndef` guards.
const PREAMBLE_MATH_CONSTANTS: &[&str] = &[
    "M_PI", "M_PI_2", "M_PI_4", "M_2PI", "M_1_PI", "M_2_PI", "M_E", "M_SQRT2",
];

const WE_COMPAT_PREAMBLE: &str = r#"// ── WE compatibility helpers (auto-generated by Mural) ──────────────────────
// GLSL ES 3.00 — gl_FragColor compatibility
out vec4 fragColor;
#define gl_FragColor fragColor
// texSample* macros (WE shader convention → GLSL ES 3.00)
#define texSample2D(s, uv)           texture(s, uv)
#define texSample2DLod(s, uv, lod)   textureLod(s, uv, float(lod))
#define texSample2DGrad(s,uv,dx,dy)  textureGrad(s, uv, dx, dy)
// GLSL ES 1.0 texture* names removed in GLSL ES 3.00 — remap to built-ins.
#define texture2D(s, uv)             texture(s, uv)
#define textureCube(s, uv)           texture(s, uv)
#define texture2DLod(s, uv, lod)     textureLod(s, uv, float(lod))
#define texture2DGradEXT(s,uv,dx,dy) textureGrad(s, uv, dx, dy)
// CAST* macros
#define CAST4(x) vec4(x)
#define CAST3(x) vec3(x)
#define CAST2(x) vec2(x)
#define CAST2X2(x) mat2(x)
#define CAST3X3(x) mat3(x)
#define CAST4X4(x) mat4(x)
// frac → fract (GLSL ES)
#define frac fract
// HLSL-style intrinsics used by some WE shaders → GLSL ES equivalents.
#define lerp mix
#define rsqrt inversesqrt
#define ddx dFdx
#define ddy dFdy
#define fmod mod
#define atan2 atan
#define tex2D(s, uv) texture(s, uv)
// HLSL vector/matrix types: WE compiles these shaders as HLSL on Windows, so
// workshop effects use them (2277917763 contrast_based_sharpness: float2).
#define float2 vec2
#define float3 vec3
#define float4 vec4
#define float2x2 mat2
#define float3x3 mat3
#define float4x4 mat4
// iChannel4-7: the harness binds only 0-3; degrade higher channels to iChannel3
// so shaders referencing extra texture slots still compile (sample the last bound).
#define iChannel4 iChannel3
#define iChannel5 iChannel3
#define iChannel6 iChannel3
#define iChannel7 iChannel3
#define g_Texture4Resolution g_Texture3Resolution
#define g_Texture5Resolution g_Texture3Resolution
#define g_Texture6Resolution g_Texture3Resolution
#define g_Texture7Resolution g_Texture3Resolution
// GLSL ES 3.00 reserved words used as variable names in some WE shaders
#define sample _we_sample
#define input _we_input
// HLSL-style mul as WE defines it (row-vector convention).
#define mul(x, y) ((y) * (x))
// Math constants — not defined in GLSL ES (math.h names used by many WE shaders).
#ifndef M_PI
#define M_PI 3.14159265358979323846
#endif
#ifndef M_PI_2
#define M_PI_2 1.57079632679489661923
#endif
#ifndef M_PI_4
#define M_PI_4 0.78539816339744830962
#endif
#ifndef M_2PI
#define M_2PI 6.28318530717958647692
#endif
#ifndef M_1_PI
#define M_1_PI 0.31830988618379067154
#endif
#ifndef M_2_PI
#define M_2_PI 0.63661977236758134308
#endif
#ifndef M_E
#define M_E 2.71828182845904523536
#endif
#ifndef M_SQRT2
#define M_SQRT2 1.41421356237309504880
#endif
// saturate — HLSL built-in, not in GLSL ES
float saturate(float x) { return clamp(x, 0.0, 1.0); }
vec2  saturate(vec2  x) { return clamp(x, vec2(0.0),  vec2(1.0));  }
vec3  saturate(vec3  x) { return clamp(x, vec3(0.0),  vec3(1.0));  }
vec4  saturate(vec4  x) { return clamp(x, vec4(0.0),  vec4(1.0));  }
// log10 — HLSL built-in, not in GLSL ES
float log10(float x) { return log(x) * 0.43429448190325176; }
vec2  log10(vec2  x) { return log(x) * 0.43429448190325176; }
vec3  log10(vec3  x) { return log(x) * 0.43429448190325176; }
vec4  log10(vec4  x) { return log(x) * 0.43429448190325176; }
// HLSL-style lenient overloads (scalar broadcast, vector truncation, int
// arguments) for built-ins WE shaders call that way; reached via the macros below.
float _we_pow(float a, float b) { return pow(a, b); }
vec2 _we_pow(float a, vec2 b) { return pow(vec2(a), b); }
vec3 _we_pow(float a, vec3 b) { return pow(vec3(a), b); }
vec4 _we_pow(float a, vec4 b) { return pow(vec4(a), b); }
float _we_pow(float a, int b) { return pow(a, float(b)); }
vec2 _we_pow(vec2 a, float b) { return pow(a, vec2(b)); }
vec2 _we_pow(vec2 a, vec2 b) { return pow(a, b); }
vec2 _we_pow(vec2 a, vec3 b) { return pow(a, b.xy); }
vec2 _we_pow(vec2 a, vec4 b) { return pow(a, b.xy); }
vec2 _we_pow(vec2 a, int b) { return pow(a, vec2(float(b))); }
vec3 _we_pow(vec3 a, float b) { return pow(a, vec3(b)); }
vec2 _we_pow(vec3 a, vec2 b) { return pow(a.xy, b); }
vec3 _we_pow(vec3 a, vec3 b) { return pow(a, b); }
vec3 _we_pow(vec3 a, vec4 b) { return pow(a, b.xyz); }
vec3 _we_pow(vec3 a, int b) { return pow(a, vec3(float(b))); }
vec4 _we_pow(vec4 a, float b) { return pow(a, vec4(b)); }
vec2 _we_pow(vec4 a, vec2 b) { return pow(a.xy, b); }
vec3 _we_pow(vec4 a, vec3 b) { return pow(a.xyz, b); }
vec4 _we_pow(vec4 a, vec4 b) { return pow(a, b); }
vec4 _we_pow(vec4 a, int b) { return pow(a, vec4(float(b))); }
float _we_mix(float a, float b, float t) { return mix(a, b, t); }
vec2 _we_mix(float a, vec2 b, float t) { return mix(vec2(a), b, t); }
vec2 _we_mix(float a, vec2 b, vec2 t) { return mix(vec2(a), b, t); }
vec2 _we_mix(float a, vec2 b, bvec2 t) { return mix(vec2(a), b, t); }
vec3 _we_mix(float a, vec3 b, float t) { return mix(vec3(a), b, t); }
vec3 _we_mix(float a, vec3 b, vec3 t) { return mix(vec3(a), b, t); }
vec3 _we_mix(float a, vec3 b, bvec3 t) { return mix(vec3(a), b, t); }
vec4 _we_mix(float a, vec4 b, float t) { return mix(vec4(a), b, t); }
vec2 _we_mix(float a, float b, vec2 t) { return mix(vec2(a), vec2(b), t); }
vec3 _we_mix(float a, float b, vec3 t) { return mix(vec3(a), vec3(b), t); }
vec4 _we_mix(float a, float b, vec4 t) { return mix(vec4(a), vec4(b), t); }
vec4 _we_mix(float a, vec4 b, vec4 t) { return mix(vec4(a), b, t); }
vec4 _we_mix(float a, vec4 b, bvec4 t) { return mix(vec4(a), b, t); }
vec2 _we_mix(vec2 a, float b, float t) { return mix(a, vec2(b), t); }
vec2 _we_mix(vec2 a, float b, vec2 t) { return mix(a, vec2(b), t); }
vec2 _we_mix(vec2 a, float b, bvec2 t) { return mix(a, vec2(b), t); }
vec2 _we_mix(vec2 a, vec2 b, float t) { return mix(a, b, t); }
vec2 _we_mix(vec2 a, vec2 b, vec2 t) { return mix(a, b, t); }
vec2 _we_mix(vec2 a, vec2 b, bvec2 t) { return mix(a, b, t); }
vec2 _we_mix(vec2 a, vec3 b, float t) { return mix(a, b.xy, t); }
vec2 _we_mix(vec2 a, vec3 b, vec2 t) { return mix(a, b.xy, t); }
vec2 _we_mix(vec2 a, vec3 b, bvec2 t) { return mix(a, b.xy, t); }
vec2 _we_mix(vec2 a, vec4 b, float t) { return mix(a, b.xy, t); }
vec2 _we_mix(vec2 a, vec4 b, vec2 t) { return mix(a, b.xy, t); }
vec2 _we_mix(vec2 a, vec4 b, bvec2 t) { return mix(a, b.xy, t); }
vec3 _we_mix(vec3 a, float b, float t) { return mix(a, vec3(b), t); }
vec3 _we_mix(vec3 a, float b, vec3 t) { return mix(a, vec3(b), t); }
vec3 _we_mix(vec3 a, float b, bvec3 t) { return mix(a, vec3(b), t); }
vec2 _we_mix(vec3 a, vec2 b, float t) { return mix(a.xy, b, t); }
vec2 _we_mix(vec3 a, vec2 b, vec2 t) { return mix(a.xy, b, t); }
vec2 _we_mix(vec3 a, vec2 b, bvec2 t) { return mix(a.xy, b, t); }
vec3 _we_mix(vec3 a, vec3 b, float t) { return mix(a, b, t); }
vec3 _we_mix(vec3 a, vec3 b, vec3 t) { return mix(a, b, t); }
vec3 _we_mix(vec3 a, vec3 b, bvec3 t) { return mix(a, b, t); }
vec3 _we_mix(vec3 a, vec4 b, float t) { return mix(a, b.xyz, t); }
vec3 _we_mix(vec3 a, vec4 b, vec3 t) { return mix(a, b.xyz, t); }
vec3 _we_mix(vec3 a, vec4 b, bvec3 t) { return mix(a, b.xyz, t); }
vec4 _we_mix(vec4 a, float b, float t) { return mix(a, vec4(b), t); }
vec4 _we_mix(vec4 a, float b, vec4 t) { return mix(a, vec4(b), t); }
vec4 _we_mix(vec4 a, float b, bvec4 t) { return mix(a, vec4(b), t); }
vec2 _we_mix(vec4 a, vec2 b, float t) { return mix(a.xy, b, t); }
vec2 _we_mix(vec4 a, vec2 b, vec2 t) { return mix(a.xy, b, t); }
vec2 _we_mix(vec4 a, vec2 b, bvec2 t) { return mix(a.xy, b, t); }
vec3 _we_mix(vec4 a, vec3 b, float t) { return mix(a.xyz, b, t); }
vec3 _we_mix(vec4 a, vec3 b, vec3 t) { return mix(a.xyz, b, t); }
vec3 _we_mix(vec4 a, vec3 b, bvec3 t) { return mix(a.xyz, b, t); }
vec4 _we_mix(vec4 a, vec4 b, float t) { return mix(a, b, t); }
vec4 _we_mix(vec4 a, vec4 b, vec4 t) { return mix(a, b, t); }
vec4 _we_mix(vec4 a, vec4 b, bvec4 t) { return mix(a, b, t); }
float _we_step(float e, float x) { return step(e, x); }
vec2 _we_step(float e, vec2 x) { return step(e, x); }
vec3 _we_step(float e, vec3 x) { return step(e, x); }
vec4 _we_step(float e, vec4 x) { return step(e, x); }
vec2 _we_step(vec2 e, float x) { return step(e, vec2(x)); }
vec2 _we_step(vec2 e, vec2 x) { return step(e, x); }
vec2 _we_step(vec2 e, vec3 x) { return step(e, x.xy); }
vec2 _we_step(vec2 e, vec4 x) { return step(e, x.xy); }
vec3 _we_step(vec3 e, float x) { return step(e, vec3(x)); }
vec2 _we_step(vec3 e, vec2 x) { return step(e.xy, x); }
vec3 _we_step(vec3 e, vec3 x) { return step(e, x); }
vec3 _we_step(vec3 e, vec4 x) { return step(e, x.xyz); }
vec4 _we_step(vec4 e, float x) { return step(e, vec4(x)); }
vec2 _we_step(vec4 e, vec2 x) { return step(e.xy, x); }
vec3 _we_step(vec4 e, vec3 x) { return step(e.xyz, x); }
vec4 _we_step(vec4 e, vec4 x) { return step(e, x); }
float _we_mod(float a, float b) { return mod(a, b); }
vec2 _we_mod(vec2 a, vec2 b) { return mod(a, b); }
vec2 _we_mod(vec2 a, float b) { return mod(a, b); }
vec3 _we_mod(vec3 a, vec3 b) { return mod(a, b); }
vec3 _we_mod(vec3 a, float b) { return mod(a, b); }
vec4 _we_mod(vec4 a, vec4 b) { return mod(a, b); }
vec4 _we_mod(vec4 a, float b) { return mod(a, b); }
int _we_mod(int a, int b) { return a - b * (a / b); }
float _we_mod(float a, int b) { return mod(a, float(b)); }
float _we_mod(int a, float b) { return mod(float(a), b); }
#define pow _we_pow
#define mix _we_mix
#define step _we_step
#define mod _we_mod
// rotateVec2: from WE common.h — rotates a 2D vector by angle (radians)
// Must appear before v_TexCoordRipple which is replaced with a function that calls it.
vec2 rotateVec2(vec2 v, float a) {
    float s = sin(a); float c = cos(a);
    return vec2(v.x * c - v.y * s, v.x * s + v.y * c);
}
// WE varying stubs (vertex shader outputs synthesised for fullscreen rendering)
// ── Position / scroll ────────────────────────────────────────────────────────
#define v_Scroll             vec2(0.0)
#define v_ParallaxOffset     (iMouse / iResolution)
#define v_PixelCoord         (vUv * iResolution)
#define v_PixelSize          (1.0 / iResolution)
#define v_Position           vec3(vUv, 0.0)
// ── Direction ────────────────────────────────────────────────────────────────
// Static fallback stub. When the shader uses g_Direction the upgrade pass replaces
// this with rotateVec2((0,1),-a) so offset=(cos(a),-sin(a)) gives upward apparent shift.
#define v_Direction          vec2(0.0, -1.0)
// ── Texture-coordinate families (two UV pairs in a vec4) ─────────────────────
#define v_TexCoord01         vec4(vUv, vUv)
#define v_TexCoordClouds     vec4(vUv, vUv)
#define v_TexCoordRipple     vec4(vUv, vUv)
#define v_TexCoordPerspective vec3(vUv, 1.0)
#define v_TexCoordNoise      vec4(vUv, vUv)
#define v_NoiseTexCoord      vec4(vUv, vUv)
#define v_TexCoordFx         vec4(vUv, vUv)
#define v_TexCoordNitro      vec4(vUv, vUv)
#define v_TexCoordGlitch     vec4(vUv, vUv)
#define v_TexCoordVHSNoise   vec4(vUv, vUv)
#define v_TexCoordIris       vec4(vUv, vUv)
#define v_TexCoordSoftMask   vec4(vUv, vUv)
#define v_TexCoordKernel     vec4(vUv, vUv)
#define v_TexCoordOpacity    vec4(vUv, vUv)
#define v_TexCoordBase       vec4(vUv, vUv)
#define v_TexCoordMask       vec4(vUv, vUv)
#define v_TexCoord23         vec4(vUv, vUv)
#define v_TexCoord45         vec4(vUv, vUv)
#define v_NoiseCoord         vec4(vUv, vUv)
#define v_ReflectedCoord     vec2(vUv.x, 1.0 - vUv.y)
#define v_PerspCoord         vec4(vUv, 0.0, 1.0)
// Screen coord: .z = 1.0 so the common `xy / z` perspective divide is a no-op.
#define v_ScreenCoord        vec4(vUv, 1.0, 1.0)
#define v_RefractTexCoord    vUv
#define v_CutUV              vUv
// ── Pointer / interaction ─────────────────────────────────────────────────────
#define v_PointerUV          (iMouse / iResolution)
#define v_PointerUVLast      (iMouse / iResolution)
#define v_PointDelta         vec2(0.0)
#define v_PointerScale       1.0
// ── Audio reactivity (harness provides iAudio* uniforms) ─────────────────────
#define v_AudioPulse         iAudioAmplitude
// ── Per-instance / particle params ───────────────────────────────────────────
#define v_Bounds             vec4(0.0, 0.0, 1.0, 1.0)
#define v_Params             vec4(0.5, 0.5, 0.5, 0.5)
#define v_Blend              0.0
#define v_Cycles             0.0
#define v_Pulse              0.0
#define v_Damp               0.0
#define v_Ratio              1.0
#define v_Scale              1.0
#define v_Size               1.0
#define v_SizeMultiplier     vec2(1.0)
#define v_Magnitude          1.0
#define v_Animate            0.0
#define v_Offset             vec2(0.0)
#define v_Gamma              1.0
#define v_Highlights         0.0
#define v_Aperture           vec2(1.0, 1.0)
#define v_StepSize           vec4(1.0 / iResolution, 1.0 / iResolution)
#define v_Transform          mat4(1.0)
#define v_TexCoordGlitchBase vec4(vUv, vUv)
#define v_ShiftAmount        0.0
// ApplyBlending from WE common_blending.h (modes: 0=Normal 1=Add 2=Multiply 3=Screen 9=Additive)
vec3 WE_ApplyBlending(int mode, vec3 base, vec3 over, float a) {
    if (mode == 1) return base + over * a;
    if (mode == 2) return base * mix(vec3(1.0), over, a);
    if (mode == 3) return 1.0 - (1.0-base)*(1.0 - over*a);
    if (mode == 9) return mix(base, min(base + over, vec3(1.0)), a);
    return mix(base, over, a); // 0 = Normal (default)
}
#define ApplyBlending(m,b,o,a) WE_ApplyBlending(m,b,o,a)
// WE common.h blur helpers — optimised Gaussian blur along a direction vector.
// dir should be a texel-space step, e.g. vec2(1.0/iResolution.x, 0.0).
// Uses texture() directly (GLSL ES 3.00) to avoid recursive macro expansion.
vec4 blur5a(vec2 uv, vec2 dir) {
    vec4 c = vec4(0.0);
    vec2 o1 = dir * 1.3333333333333333;
    c += texture(iChannel0, uv)      * 0.29411764705882354;
    c += texture(iChannel0, uv + o1) * 0.35294117647058826;
    c += texture(iChannel0, uv - o1) * 0.35294117647058826;
    return c;
}
vec4 blur9a(vec2 uv, vec2 dir) {
    vec4 c = vec4(0.0);
    vec2 o1 = dir * 1.3846153846;
    vec2 o2 = dir * 3.2307692308;
    c += texture(iChannel0, uv)      * 0.2270270270;
    c += texture(iChannel0, uv + o1) * 0.3162162162;
    c += texture(iChannel0, uv - o1) * 0.3162162162;
    c += texture(iChannel0, uv + o2) * 0.0702702703;
    c += texture(iChannel0, uv - o2) * 0.0702702703;
    return c;
}
vec4 blur13a(vec2 uv, vec2 dir) {
    vec4 c = vec4(0.0);
    vec2 o1 = dir * 1.411764705882353;
    vec2 o2 = dir * 3.2941176470588234;
    vec2 o3 = dir * 5.176470588235294;
    c += texture(iChannel0, uv)      * 0.1964825501511404;
    c += texture(iChannel0, uv + o1) * 0.2969069646728344;
    c += texture(iChannel0, uv - o1) * 0.2969069646728344;
    c += texture(iChannel0, uv + o2) * 0.0944703978504473;
    c += texture(iChannel0, uv - o2) * 0.0944703978504473;
    c += texture(iChannel0, uv + o3) * 0.0103813624011481;
    c += texture(iChannel0, uv - o3) * 0.0103813624011481;
    return c;
}
// ─────────────────────────────────────────────────────────────────────────────

"#;

// ── Line predicates ───────────────────────────────────────────────────────────

fn is_harness_uniform_decl(line: &str) -> bool {
    if !line.starts_with("uniform ") {
        return false;
    }
    if line.contains("sampler2D") && line.contains("g_Texture") {
        return true;
    }
    // g_TextureNResolution: the harness provides these (as vec2); a shader's own
    // `uniform vec4 g_TextureNResolution;` would be a redefinition.
    if line.contains("g_Texture") && line.contains("Resolution") {
        return true;
    }
    // Scalar globals the harness preamble declares and the app drives. These must
    // be stripped even when carrying a `// {JSON}` annotation — otherwise they get
    // extracted as a property and re-declared in propDecls, producing a GLSL
    // redefinition against the preamble's own declaration.
    const HARNESS_OWNED: &[&str] = &["g_UserAlpha", "g_Alpha", "g_Daytime"];
    if let Some(tok) = line.split_whitespace().nth(2) {
        let name = tok
            .trim_end_matches(';')
            .split(['[', ';', ','])
            .next()
            .unwrap_or("");
        if HARNESS_OWNED.contains(&name) {
            return true;
        }
    }
    const REPLACED: &[&str] = &[
        "g_Time",
        "g_Resolution",
        "g_TexelSize",
        "g_ModelViewProjectionMatrix",
        "g_ModelViewProjectionMatrixInverse",
        "g_EffectTextureProjectionMatrix",
        "g_EffectTextureProjectionMatrixInverse",
        "g_LayerModelMatrix",
        "g_ModelMatrix",
        "g_EffectModelViewProjectionMatrix",
        "g_PointerPosition",
        "g_PointerPositionLast",
        "g_PointerState",
        "g_Frametime",
        "g_Screen",
    ];
    if REPLACED.iter().any(|name| line.contains(name)) {
        return true;
    }
    // Also drop uniform declarations for WE_KNOWN_GLOBALS — inject_header
    // provides these with their correct default values.
    // Exception: annotated uniforms (// {JSON}) are handled by try_parse_material_uniform.
    !line.contains("// {")
        && WE_KNOWN_GLOBALS
            .iter()
            .any(|(name, _, _, _)| line.contains(name))
}

fn is_we_varying_decl(line: &str) -> bool {
    line.starts_with("varying ")
}

// ── Material uniform annotation parser ───────────────────────────────────────

enum MaterialUniformResult {
    Property(String, Option<String>, PropertyDef),
    /// A vector constant the UI has no property kind for: baked into a
    /// global (`glsl_type`, name, material key, default components).
    BakedConst(String, String, Option<String>, Vec<f64>),
}

/// `vecN name = vecN(...);` for a baked material vector, from the scene's
/// value for it (`"x y"`, a number, or `{"value": ...}`) or else its default,
/// padded with zeros.
fn baked_vector_decl(
    ty: &str,
    name: &str,
    default: &[f64],
    scene_val: Option<&JsonValue>,
) -> String {
    let n: usize = ty.trim_start_matches("vec").parse().unwrap_or(4);
    let scene_val = scene_val.map(|v| v.get("value").unwrap_or(v));
    let from_scene: Option<Vec<f64>> = scene_val
        .and_then(|v| match v {
            JsonValue::String(s) => Some(
                s.split_whitespace()
                    .filter_map(|x| x.parse().ok())
                    .collect(),
            ),
            JsonValue::Number(x) => x.as_f64().map(|x| vec![x; n]),
            _ => None,
        })
        .filter(|v: &Vec<f64>| !v.is_empty());
    let vals = from_scene.as_deref().unwrap_or(default);
    let mut comps: Vec<String> = vals
        .iter()
        .take(n)
        .map(|f| {
            if f.fract() == 0.0 && f.abs() < 1e15 {
                format!("{}.0", *f as i64)
            } else {
                format!("{f}")
            }
        })
        .collect();
    while comps.len() < n {
        comps.push("0.0".to_string());
    }
    format!("{ty} {name} = {ty}({});", comps.join(", "))
}

fn try_parse_material_uniform(line: &str) -> Option<MaterialUniformResult> {
    let t = line.trim();
    if !t.starts_with("uniform ") {
        return None;
    }

    let json_start = t.find("// {")?;
    let json_str = &t[json_start + 3..];

    let meta: JsonValue = serde_json::from_str(json_str).ok()?;
    if !meta.is_object() {
        return None;
    }

    let before = t[..json_start].trim().trim_end_matches(';').trim();
    let parts: Vec<&str> = before.split_whitespace().collect();
    if parts.len() < 3 || parts[0] != "uniform" {
        return None;
    }
    let glsl_type = parts[1];
    let name = parts[2].trim_end_matches(';').trim();

    // Any annotated uniform is a material constant, whatever its prefix:
    // workshop shaders also use `u_Scale` and the like.
    if glsl_type.starts_with("sampler") {
        return None;
    }

    let mat_key = meta
        .get("material")
        .and_then(|v| v.as_str())
        .map(str::to_string);

    let label = meta
        .get("label")
        .and_then(|v| v.as_str())
        .unwrap_or(name)
        .to_string();
    let type_hint = meta.get("type").and_then(|v| v.as_str());
    let default_val = meta.get("default").unwrap_or(&JsonValue::Null);
    let range = meta.get("range");

    let as_f64 = |v: &JsonValue| -> Option<f64> {
        v.as_f64()
            .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
    };

    let prop = match glsl_type {
        "float" | "int" => {
            let default = as_f64(default_val).unwrap_or(0.0);
            let (min, max) = if let Some(r) = range {
                let min = as_f64(r.get(0).unwrap_or(&JsonValue::Null)).unwrap_or(0.0);
                let max = as_f64(r.get(1).unwrap_or(&JsonValue::Null)).unwrap_or(1.0);
                (min, max)
            } else {
                (0.0, 1.0)
            };
            PropertyDef::Slider {
                label,
                default,
                min,
                max,
                step: None,
                uniform: Some(name.to_string()),
            }
        }
        "bool" => {
            let default = default_val.as_bool().unwrap_or(false);
            PropertyDef::Toggle {
                label,
                default,
                uniform: Some(name.to_string()),
            }
        }
        "vec3" | "vec4" if type_hint == Some("color") => {
            let hex = default_val
                .as_str()
                .and_then(we_rgb_to_hex)
                .unwrap_or_else(|| "#ffffff".to_string());
            PropertyDef::Color {
                label,
                default: hex,
                uniform: Some(name.to_string()),
            }
        }
        "vec2" | "vec3" | "vec4" => {
            let n: usize = glsl_type[3..].parse().unwrap_or(4);
            let floats: Vec<f64> = default_val
                .as_str()
                .unwrap_or("")
                .split_whitespace()
                .filter_map(|s| s.parse::<f64>().ok())
                .collect();

            // Only an untyped vec3 in [0,1] is taken for a colour: a colour
            // property is declared vec3, so a vec4 (2142532648's perspective
            // warp `g_PerspectiveVars`, default "0 0 0 0") lost its `.w`.
            if n == 3 && floats.len() >= n && floats.iter().all(|&v| (0.0..=1.0).contains(&v)) {
                let hex = we_rgb_to_hex(
                    &floats[..3]
                        .iter()
                        .map(|v| v.to_string())
                        .collect::<Vec<_>>()
                        .join(" "),
                )
                .unwrap_or_else(|| "#ffffff".to_string());
                PropertyDef::Color {
                    label,
                    default: hex,
                    uniform: Some(name.to_string()),
                }
            } else {
                return Some(MaterialUniformResult::BakedConst(
                    glsl_type.to_string(),
                    name.to_string(),
                    mat_key,
                    floats,
                ));
            }
        }
        _ => return None,
    };

    Some(MaterialUniformResult::Property(
        name.to_string(),
        mat_key,
        prop,
    ))
}

/// Convert a WE `"R G B"` float-triplet string to `"#rrggbb"` hex.
pub(super) fn we_rgb_to_hex(s: &str) -> Option<String> {
    let parts: Vec<f64> = s
        .split_whitespace()
        .filter_map(|x| x.parse().ok())
        .collect();
    if parts.len() < 3 {
        return None;
    }
    let r = (parts[0].clamp(0.0, 1.0) * 255.0).round() as u8;
    let g = (parts[1].clamp(0.0, 1.0) * 255.0).round() as u8;
    let b = (parts[2].clamp(0.0, 1.0) * 255.0).round() as u8;
    Some(format!("#{:02x}{:02x}{:02x}", r, g, b))
}

// ── WE engine-global uniform inference ───────────────────────────────────────

static WE_KNOWN_GLOBALS: &[(&str, &str, &str, &[f64])] = &[
    ("g_Scale", "scale", "float", &[1.0]),
    ("g_Strength", "strength", "float", &[0.5]),
    ("g_Friction", "friction", "float", &[1.0]),
    ("g_Speed", "speed", "float", &[1.0]),
    ("g_Feather", "feather", "float", &[0.0]),
    ("g_BlendOffset", "blendoffset", "float", &[0.0]),
    ("g_Perspective", "perspective", "float", &[0.0]),
    (
        "g_TextureReductionScale",
        "texturereductionscale",
        "float",
        &[1.0],
    ),
    ("g_AudioReactivity", "audioreactivity", "float", &[1.0]),
    ("g_Multiply", "multiply", "float", &[1.0]),
    ("g_TimeScale", "timescale", "float", &[1.0]),
    ("g_Center", "center", "vec2", &[0.5, 0.5]),
    ("g_SpinCenter", "spincenter", "vec2", &[0.5, 0.5]),
    // WE's camera-parallax position, 0..1 per axis: centred with no pointer,
    // as the harness assumes. depthparallax maps it through `* 2 - 1`, so the
    // old (0, 0) was the corner, pushing Breaking the Clouds 3415190399's
    // strong front layer (center 1, scale y 2) a fifth of the frame down.
    (
        "g_ParallaxPosition",
        "parallaxposition",
        "vec2",
        &[0.5, 0.5],
    ),
    ("g_Offset", "offset", "vec2", &[0.0, 0.0]),
    ("g_Point0", "point0", "vec2", &[0.25, 0.25]),
    ("g_Point1", "point1", "vec2", &[0.75, 0.25]),
    ("g_Point2", "point2", "vec2", &[0.25, 0.75]),
    ("g_Point3", "point3", "vec2", &[0.75, 0.75]),
    // A 2D scene's orthographic camera is effectively at infinity along +z:
    // view directions stay +z, and 3011126896's ray-marched atmosphere around
    // a planet at the origin misses it, as in WE (whose frame is unchanged by
    // that effect: 0.999). At (0,0,1) the eye sat inside it and drew black.
    ("g_EyePosition", "eyeposition", "vec3", &[0.0, 0.0, 1.0e6]),
    ("g_ViewForward", "viewforward", "vec3", &[0.0, 0.0, -1.0]),
    ("g_ViewRight", "viewright", "vec3", &[1.0, 0.0, 0.0]),
    ("g_ViewUp", "viewup", "vec3", &[0.0, 1.0, 0.0]),
    ("g_Bounds", "bounds", "vec4", &[0.0, 0.0, 1.0, 1.0]),
    (
        "g_DirectionWeights",
        "directionweights",
        "vec4",
        &[1.0, 1.0, 1.0, 1.0],
    ),
    (
        "g_PulseThresholds",
        "pulsethresholds",
        "vec4",
        &[0.0, 0.33, 0.66, 1.0],
    ),
    (
        "g_CloudScales",
        "cloudscales",
        "vec4",
        &[1.0, 1.0, 1.0, 1.0],
    ),
    (
        "g_CloudSpeeds",
        "cloudspeeds",
        "vec4",
        &[1.0, 1.0, 1.0, 1.0],
    ),
    (
        "g_NitroRanges",
        "nitroranges",
        "vec4",
        &[0.0, 0.33, 0.66, 1.0],
    ),
    (
        "g_NitroScales",
        "nitroscales",
        "vec4",
        &[1.0, 1.0, 1.0, 1.0],
    ),
    (
        "g_NitroSpeeds",
        "nitrospeeds",
        "vec4",
        &[1.0, 1.0, 1.0, 1.0],
    ),
    (
        "g_LightsColorRadius",
        "lightscolorradius",
        "vec4",
        &[1.0, 1.0, 1.0, 0.5],
    ),
    (
        "g_LightsPosition",
        "lightsposition",
        "vec4",
        &[0.5, 0.5, 0.5, 0.5],
    ),
];

fn try_infer_we_engine_global(line: &str, ctx: &WeGlslContext) -> Option<(String, String)> {
    let t = line.trim();
    if !t.starts_with("uniform ") || t.contains("// {") {
        return None;
    }

    let decl = t["uniform ".len()..].trim_end_matches(';').trim();

    if decl.contains('[') {
        let base = decl.split('[').next().unwrap_or(decl).trim();
        let parts: Vec<&str> = base.split_whitespace().collect();
        let name = parts.last().copied().unwrap_or("");
        if !name.starts_with("g_") {
            return None;
        }
        if WE_KNOWN_GLOBALS.iter().any(|(n, _, _, _)| *n == name)
            || name.starts_with("g_AudioSpectrum")
        {
            return Some((line.to_string(), name.to_string()));
        }
        return None;
    }

    let parts: Vec<&str> = decl.split_whitespace().collect();
    if parts.len() < 2 {
        return None;
    }
    let declared_type = parts[0];
    let name = parts[parts.len() - 1].trim_end_matches(';');
    if !name.starts_with("g_") {
        return None;
    }

    let (_n, mat_key, _default_type, defaults) =
        WE_KNOWN_GLOBALS.iter().find(|(n, _, _, _)| *n == name)?;

    let components = resolve_components(mat_key, defaults, ctx);
    let init = build_glsl_literal(declared_type, &components);
    Some((
        format!("{} {} = {};", declared_type, name, init),
        name.to_string(),
    ))
}

fn resolve_components(mat_key: &str, defaults: &[f64], ctx: &WeGlslContext) -> Vec<f64> {
    if let Some(v) = ctx.const_shader_values.get(mat_key) {
        if let Some(f) = v.as_f64() {
            return vec![f; defaults.len()];
        }
    }
    defaults.to_vec()
}

fn glsl_dim(ty: &str) -> usize {
    ty.strip_prefix("vec").and_then(|n| n.parse().ok()).unwrap_or(1)
}

fn build_glsl_literal(glsl_type: &str, components: &[f64]) -> String {
    match (glsl_type, components.len()) {
        ("float", _) | ("int", _) => glsl_fmt_f64(components[0]),
        ("vec2", 2) => format!(
            "vec2({}, {})",
            glsl_fmt_f64(components[0]),
            glsl_fmt_f64(components[1])
        ),
        ("vec3", 3) => format!(
            "vec3({}, {}, {})",
            glsl_fmt_f64(components[0]),
            glsl_fmt_f64(components[1]),
            glsl_fmt_f64(components[2])
        ),
        ("vec4", 4) => format!(
            "vec4({}, {}, {}, {})",
            glsl_fmt_f64(components[0]),
            glsl_fmt_f64(components[1]),
            glsl_fmt_f64(components[2]),
            glsl_fmt_f64(components[3])
        ),
        _ => {
            let cs: Vec<String> = components.iter().map(|&f| glsl_fmt_f64(f)).collect();
            format!("{}({})", glsl_type, cs.join(", "))
        }
    }
}

fn glsl_fmt_f64(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e9 {
        format!("{:.1}", v)
    } else {
        format!("{}", v)
    }
}

/// WE renders a solid layer's effects into a target the size of the layer
/// (its `size`), so `g_Texture0Resolution` is that size and an inlined MVP quad
/// spans it in pixels, cover-cropped to the screen. Mural's target is the
/// canvas. A solid layer has nothing to sample, so the shader can see the
/// layer size as a constant, while the quad keeps the real canvas uniform to
/// find the visible part. GraspOfTheAbyss (3141421197) ray-marches a 128x128
/// solid layer from `2 * v_Position / g_Texture0Resolution.y`.
pub fn solid_layer_resolution(src: &str, size: [f64; 2]) -> String {
    let (w, h) = (size[0].max(1.0), size[1].max(1.0));
    const QUAD: &str = "vec3((vUv * 2.0 - 1.0) * g_Texture0Resolution.xy * 0.5, 0.0)";
    const MVP: &str = "mat4(2.0 / g_Texture0Resolution.x, 0.0, 0.0, 0.0, 0.0, 2.0 / g_Texture0Resolution.y,";
    let s = src.replace(QUAD, "\u{1}QUAD").replace(MVP, "\u{1}MVP");
    let s = Regex::new(r"\bg_Texture0Resolution\b")
        .unwrap()
        .replace_all(&s, format!("vec2({w:?}, {h:?})").as_str())
        .into_owned();
    let r = "g_Texture0Resolution";
    let vis = format!("vec2(min({w:?}, {h:?} * {r}.x / {r}.y), min({h:?}, {w:?} * {r}.y / {r}.x))");
    s.replace("\u{1}QUAD", &format!("vec3((vUv * 2.0 - 1.0) * {vis} * 0.5, 0.0)"))
        .replace("\u{1}MVP", &format!("mat4(2.0 / {vis}.x, 0.0, 0.0, 0.0, 0.0, 2.0 / {vis}.y,"))
}

// ── Vertex-shader inlining ──────────────────────────────────────────────────────

/// `g_TextureNResolution` (any swizzle; `.zw` is the image size in WE) →
/// the harness's `_we_layerSizeN`, the input layer's own image size.
fn layer_sized_resolutions(code: &str) -> String {
    Regex::new(r"\bg_Texture([0-3])Resolution\b(\.[xyzw]+)?")
        .unwrap()
        .replace_all(code, |c: &regex::Captures| {
            let swizzle = c.get(2).map_or(String::new(), |m| {
                m.as_str().replace('z', "x").replace('w', "y")
            });
            format!("_we_layerSize{}{swizzle}", &c[1])
        })
        .into_owned()
}

/// The local an inlined varying becomes. `v_TexCoord`'s must not contain its
/// own name: the later `v_TexCoord.xy`/`.zw` → `vUv` remap would rewrite it.
fn inlined_local(name: &str) -> String {
    if name == "v_TexCoord" {
        "_we_texCoord".to_string()
    } else {
        format!("_we_{name}")
    }
}

/// Merge an effect's vertex shader into its (already preprocessed) fragment
/// source so the non-array varyings the fragment reads are computed per pixel.
///
/// The vertex `main()` becomes `_we_vertex_main()`, called first thing in the
/// fragment's `main()`; each used varying `v_X` becomes a global `_we_v_X` of its
/// declared type (renamed in both shaders so the preamble's `#define v_X` stubs
/// no longer apply). Attributes become locals: `a_TexCoord` = `vUv`, `a_Position`
/// = the full-screen quad in clip space. Vertex-only uniforms are carried over
/// (the normal pipeline then turns annotated ones into properties). Effect vertex
/// shaders compute texture coordinates affinely, so per-pixel evaluation matches
/// the interpolated values.
///
/// Returns the merged source and the inlined varying names, or `None` when the
/// fragment uses none of the vertex shader's non-array varyings.
/// The vec2 varyings (and vec4 pairs of coordinates), other than v_TexCoord,
/// that the vertex shader derives from `a_TexCoord` and the fragment uses
/// only as a sampling coordinate
/// (directly or through one local copy). Empty unless every varying the
/// fragment reads that derives from `a_TexCoord` is such a coordinate, so
/// flipping `a_TexCoord` cannot reach fragment maths.
fn sampled_texcoord_varyings(
    vsrc: &str,
    frag_code: &str,
    varyings: &[(String, String, bool)],
) -> Vec<String> {
    let re_assign =
        Regex::new(r"(?m)(?:^|[;{}])\s*(?:\w+\s+)?(\w+)(?:\s*\.\s*\w+)?\s*[-+*/]?=([^=;][^;]*);")
            .unwrap();
    let re_ident = Regex::new(r"\b[A-Za-z_]\w*\b").unwrap();
    let mut deps: HashMap<String, std::collections::BTreeSet<String>> = HashMap::new();
    for c in re_assign.captures_iter(vsrc) {
        let e = deps.entry(c[1].to_string()).or_default();
        for m in re_ident.find_iter(&c[2]) {
            e.insert(m.as_str().to_string());
        }
    }
    let from_texcoord = |name: &str| {
        let mut stack = vec![name.to_string()];
        let mut seen = std::collections::BTreeSet::new();
        while let Some(n) = stack.pop() {
            if n == "a_TexCoord" {
                return true;
            }
            if seen.insert(n.clone()) {
                stack.extend(deps.get(&n).into_iter().flatten().cloned());
            }
        }
        false
    };
    let sampled_only = |name: &str| {
        let sample = Regex::new(&format!(
            r"\b(?:texSample2D|texSample2DLod|texture2D|texture2DLod|texture)\s*\(\s*\w+\s*,\s*{name}(?:\s*\.\s*(?:xy|zw))?\s*[,)]"
        ))
        .unwrap();
        let rest = sample.replace_all(frag_code, "");
        let copy = Regex::new(&format!(r"\b(\w+)\s*=\s*{name}\s*;")).unwrap();
        let aliases: Vec<String> = copy
            .captures_iter(&rest)
            .map(|c| c[1].to_string())
            .collect();
        let rest = copy.replace_all(&rest, "");
        if Regex::new(&format!(r"\b{name}\b")).unwrap().is_match(&rest) {
            return false;
        }
        aliases.iter().all(|a| {
            let sample = Regex::new(&format!(
                r"\b(?:texSample2D|texSample2DLod|texture2D|texture2DLod|texture)\s*\(\s*\w+\s*,\s*{a}(?:\s*\.\s*(?:xy|zw))?\s*[,)]"
            ))
            .unwrap();
            let r = sample.replace_all(&rest, "");
            let decl = Regex::new(&format!(r"\bvec[24]\s+{a}\s*;")).unwrap();
            !Regex::new(&format!(r"\b{a}\b"))
                .unwrap()
                .is_match(&decl.replace_all(&r, ""))
        })
    };
    let mut out = Vec::new();
    for (ty, name, is_array) in varyings {
        if *is_array
            || name == "v_TexCoord"
            || !Regex::new(&format!(r"\b{name}\b"))
                .unwrap()
                .is_match(frag_code)
            || !from_texcoord(name)
        {
            continue;
        }
        // A vec4 carries two coordinates (.xy and .zw: clouds' two layers).
        if (ty != "vec2" && ty != "vec4") || !sampled_only(name) {
            return Vec::new();
        }
        out.push(name.clone());
    }
    out
}

fn inline_vertex_varyings(
    frag: &str,
    vertex_src: &str,
    combos: &HashMap<String, i64>,
) -> Option<(String, Vec<String>)> {
    let assets_dir = super::assets::find_we_assets_dir();
    let (vsrc, _) = super::assets::resolve_includes(
        vertex_src,
        std::path::Path::new("."),
        assets_dir.as_deref(),
    );
    let mut vcombos = parse_combo_defaults(&vsrc);
    for (k, v) in combos {
        vcombos.insert(k.clone(), *v);
    }
    let vsrc = evaluate_preprocessor(&vsrc, &vcombos);

    let re_varying = Regex::new(r"(?m)^\s*varying\s+(\w+)\s+(\w+)\s*(\[[^\]]*\])?\s*;").unwrap();
    let frag_code: String = frag
        .lines()
        .filter(|l| !l.trim_start().starts_with("varying "))
        .collect::<Vec<_>>()
        .join("\n");
    let all_varyings: Vec<(String, String, bool)> = re_varying
        .captures_iter(&vsrc)
        .map(|c| (c[1].to_string(), c[2].to_string(), c.get(3).is_some()))
        .collect();
    let used_in_frag = |name: &str| {
        Regex::new(&format!(r"\b{name}\b"))
            .unwrap()
            .is_match(&frag_code)
    };
    // v_TexCoord normally only copies a_TexCoord (or scales it by a
    // texture-size ratio that is 1 here) and is served by the vUv remap. A
    // vertex shader that then moves it in place (blend's TRANSFORMUV offsets,
    // rotates and scales `v_TexCoord.zw`) needs it inlined like any other.
    let texcoord_moved = Regex::new(r"(?m)^\s*v_TexCoord\s*(\.\w+)?\s*[-+*/]=")
        .unwrap()
        .is_match(&vsrc)
        || Regex::new(r"(?m)^\s*v_TexCoord\s*\.\s*zw\s*=[^=;]*\bv_TexCoord\s*\.\s*zw\b")
            .unwrap()
            .is_match(&vsrc)
        // perspective's projective `vec3 v_TexCoord`, divided by .z per
        // pixel. Others keep an aspect ratio or a phase in .z (twirl,
        // vignettes) and stay on the vUv path.
        || (Regex::new(r"(?m)^\s*varying\s+vec3\s+v_TexCoord\s*;")
            .unwrap()
            .is_match(&vsrc)
            && Regex::new(r"\bv_TexCoord\s*\.\s*xy\s*/\s*v_TexCoord\s*\.\s*z\b")
                .unwrap()
                .is_match(&frag_code));
    // A vertex shader that computes a value into a single spare component
    // (twirl and swing: the layer's aspect ratio in .z and the animated angle
    // in .w) which the fragment reads on its own. On the vUv path .z/.w would
    // alias vUv.x/.y, so the angle was a static gradient across the layer.
    // Only .xy is a coordinate then; .z/.w must not be flipped back.
    let texcoord_spare = !texcoord_moved
        && Regex::new(r"(?m)^\s*v_TexCoord\s*\.\s*[zw]\s*=[^=]")
            .unwrap()
            .is_match(&vsrc)
        && Regex::new(r"\bv_TexCoord\s*\.\s*[zw]\b")
            .unwrap()
            .is_match(&frag_code);
    let texcoord_moved = texcoord_moved || texcoord_spare;
    let inlinable = |name: &str| name != "v_TexCoord" || texcoord_moved;
    // A projective effect coordinate (lightshafts' `v_TexCoordFx`) maps the
    // layer through a quad whose corners WE gives top-down, and the fragment
    // does maths on it rather than sampling the layer: it needs WE's
    // orientation in and out, or the rays fan from the mirrored corner
    // (3409898821). `*Perspective` coordinates sample textures whose
    // orientation is handled elsewhere and are left alone.
    let top_down_fx: Vec<String> =
        Regex::new(r"(?m)^\s*(v_\w+)\s*(?:\.xyz)?\s*=\s*mul\(\s*vec3\(\s*a_TexCoord\.xy\s*,\s*1\.0\s*\)\s*,\s*xform\s*\)")
            .unwrap()
            .captures_iter(&vsrc)
            .map(|c| c[1].to_string())
            .filter(|n| n != "v_TexCoord" && !n.ends_with("Perspective"))
            .filter(|n| {
                Regex::new(&format!(r"\b{n}\s*\.\s*xy\s*/\s*{n}\s*\.\s*z\b"))
                    .unwrap()
                    .is_match(&frag_code)
            })
            .collect();
    // A varying the vertex shader derives from a_TexCoord and the fragment
    // only samples with is a texture coordinate in WE's top-down orientation:
    // computed from bottom-up vUv, reflection's mirrored `v_ReflectedCoord`
    // lands on the wrong side (1670028096's lake reflected the sky). Those
    // are computed top-down and flipped back to vUv's orientation.
    let mut sampled_tc: Vec<String> = if texcoord_moved || !top_down_fx.is_empty() {
        Vec::new()
    } else {
        sampled_texcoord_varyings(&vsrc, &frag_code, &all_varyings)
    };
    if !all_varyings
        .iter()
        .any(|(_, name, is_array)| !is_array && inlinable(name) && used_in_frag(name))
    {
        return None;
    }
    // Every non-array varying the vertex shader declares gets a local, not
    // only those the fragment reads: the inlined vertex main still assigns
    // the others (2798319181's `qualityNormalizer` under PRECISE).
    let inlined: Vec<(String, String)> = all_varyings
        .iter()
        .filter(|(_, name, is_array)| !is_array && inlinable(name))
        .map(|(ty, name, _)| (ty.clone(), name.clone()))
        .collect();

    // Split the vertex source into main()'s body and everything else.
    let main_pos = Regex::new(r"\bvoid\s+main\s*\(")
        .unwrap()
        .find(&vsrc)?
        .start();
    let open = main_pos + vsrc[main_pos..].find('{')?;
    let mut depth = 0i32;
    let mut close = None;
    for (i, ch) in vsrc[open..].char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(open + i);
                    break;
                }
            }
            _ => {}
        }
    }
    let close = close?;
    let body = &vsrc[open + 1..close];
    let outside = format!("{}\n{}", &vsrc[..main_pos], &vsrc[close + 1..]);

    // Names the fragment already declares (uniforms or otherwise).
    let re_decl = Regex::new(r"(?m)^\s*uniform\s+\w+\s+(\w+)").unwrap();
    let frag_uniforms: std::collections::HashSet<String> = re_decl
        .captures_iter(frag)
        .map(|c| c[1].to_string())
        .collect();

    let re_define = Regex::new(r"(?m)^\s*#define\s+(\w+)").unwrap();
    // Only treat *top-level* fragment #defines as shared with the vertex stage.
    // A #define inside a function body (e.g. `#define res …` inside main()) is
    // position-dependent: it is hoisted to just before that function later, so it
    // does NOT cover the inlined `_we_vertex_main()` spliced before main(). WE
    // compiles the two stages separately, so the vertex's own #define must be
    // kept in that case.
    let mut frag_define_lines: HashMap<String, String> = HashMap::new();
    {
        let mut depth = 0i32;
        for l in frag.lines() {
            let t = l.trim_start();
            if depth == 0 && t.starts_with('#') {
                if let Some(c) = re_define.captures(l) {
                    frag_define_lines.insert(c[1].to_string(), l.trim().to_string());
                }
            }
            for ch in l.chars() {
                match ch {
                    '{' => depth += 1,
                    '}' => depth = (depth - 1).max(0),
                    _ => {}
                }
            }
        }
    }
    // Macros the vertex code defines differently: WE compiles the stages
    // separately, so the vertex code keeps its own value under another name.
    let mut shadowed: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut vertex_define = |line: &str| -> Option<String> {
        let c = re_define.captures(line)?;
        let name = c[1].to_string();
        if frag_uniforms.contains(&name) {
            return Some(String::new()); // baked material uniform wins
        }
        if let Some(frag_line) = frag_define_lines.get(&name) {
            let norm = |l: &str| l.split_whitespace().collect::<Vec<_>>().join(" ");
            if norm(frag_line) == norm(line) {
                return Some(String::new()); // identical (shared include)
            }
            // Different value: renamed inside the vertex code (below).
            shadowed.insert(name);
        }
        None
    };
    let re_typed = Regex::new(r"^\s*uniform\s+(\w+)\s+\w+").unwrap();
    let frag_types: HashMap<String, String> = Regex::new(r"(?m)^\s*uniform\s+(\w+)\s+(\w+)")
        .unwrap()
        .captures_iter(frag)
        .map(|c| (c[2].to_string(), c[1].to_string()))
        .collect();
    let mut retyped: Vec<(String, String)> = Vec::new();
    let re_attr = Regex::new(r"^\s*attribute\s+(\w+)\s+(\w+)\s*;").unwrap();
    let mut attributes: Vec<(String, String)> = Vec::new();
    let mut top = String::new();
    for line in outside.lines() {
        let t = line.trim();
        if let Some(c) = re_attr.captures(line) {
            attributes.push((c[1].to_string(), c[2].to_string()));
            continue;
        }
        if t.starts_with("varying ") || t.starts_with("precision ") || t.starts_with("#version") {
            continue;
        }
        if let Some(c) = re_decl.captures(line) {
            if frag_uniforms.contains(&c[1]) {
                // Same material, another type in each stage (3516106265:
                // `vec2 u_refResolution` in the vertex, `float` in the
                // fragment): the vertex code reads a converted copy.
                if let (Some(v), Some(f)) = (
                    re_typed.captures(line).map(|t| t[1].to_string()),
                    frag_types.get(&c[1]),
                ) {
                    let numeric = |t: &str| t == "float" || t.starts_with("vec");
                    if &v != f && numeric(&v) && numeric(f) {
                        retyped.push((c[1].to_string(), v));
                    }
                }
                continue;
            }
        }
        if let Some(replacement) = vertex_define(line) {
            top.push_str(&replacement);
            continue;
        }
        top.push_str(line);
        top.push('\n');
    }

    // Vertex statements that write varyings we do not inline (v_TexCoord, tap
    // arrays) are dropped: those are handled by the fragment-side remaps.
    let inlined_names: Vec<&str> = inlined.iter().map(|(_, n)| n.as_str()).collect();
    let re_write = Regex::new(r"^\s*(v_\w+)\s*(\[[^\]]*\])?\s*(\.\w+)?\s*[-+*/]?=[^=]").unwrap();
    let mut fn_body = String::new();
    let mut dropping = false; // inside a dropped statement spanning lines
    for line in body.lines() {
        if !dropping {
            if let Some(c) = re_write.captures(line) {
                if !inlined_names.contains(&&c[1]) {
                    dropping = true;
                }
            }
        }
        if dropping {
            if line.contains(';') {
                dropping = false;
            }
            continue;
        }
        if let Some(replacement) = vertex_define(line) {
            fn_body.push_str(&replacement);
            continue;
        }
        fn_body.push_str(line);
        fn_body.push('\n');
    }

    // The in-place v_TexCoord move works in the layers' own texture pixels
    // (blend places a 483x215 layer at an offset inside a 1171x1276 one);
    // Mural's layer buffers are screen-sized, so that code reads the image
    // sizes the harness binds as `_we_layerSizeN` instead.
    if texcoord_moved {
        fn_body = layer_sized_resolutions(&fn_body);
    }
    // Vertex macros may already have rewritten a coordinate's a_TexCoord to
    // vUv (blend's opacity-mask scale, 1937987818); only coordinates still
    // computed from a_TexCoord in the inlined body are flipped back.
    if !sampled_tc.is_empty() {
        sampled_tc = sampled_texcoord_varyings(&fn_body, &frag_code, &all_varyings);
    }

    // A vertex shader that projects through g_ModelViewProjectionMatrix gets
    // its quad in texture pixels, centred (3141421197 ray-marches from
    // `2.0 * v_Position / g_Texture0Resolution.y`; at +-1 every pixel cast the
    // same ray). Shaders that write `gl_Position = a_Position` get clip space.
    let mvp = vsrc.contains("g_ModelViewProjectionMatrix");
    let mut locals = String::from("    vec4 _we_glPosition = vec4(0.0);\n");
    for (ty, name) in &attributes {
        let init = match (name.as_str(), ty.as_str()) {
            ("a_Position", "vec3") if mvp => {
                "vec3((vUv * 2.0 - 1.0) * g_Texture0Resolution.xy * 0.5, 0.0)".to_string()
            }
            // WE texture coordinates run top-down; vUv runs bottom-up. Code
            // that moves v_TexCoord by pixel offsets needs WE's orientation.
            ("a_TexCoord", "vec2")
                if texcoord_moved || !top_down_fx.is_empty() || !sampled_tc.is_empty() =>
            {
                "vec2(vUv.x, 1.0 - vUv.y)".to_string()
            }
            ("a_TexCoord", "vec2") => "vUv".to_string(),
            ("a_TexCoord", "vec3") => "vec3(vUv, 0.0)".to_string(),
            ("a_TexCoord", "vec4") => "vec4(vUv, vUv)".to_string(),
            ("a_Position", "vec2") => "(vUv * 2.0 - 1.0)".to_string(),
            ("a_Position", "vec3") => "vec3(vUv * 2.0 - 1.0, 0.0)".to_string(),
            ("a_Position", "vec4") => "vec4(vUv * 2.0 - 1.0, 0.0, 1.0)".to_string(),
            (_, t) => format!("{t}(0.0)"),
        };
        locals.push_str(&format!("    {ty} {name} = {init};\n"));
    }

    let mut snippet = String::from(
        "\n// ── Mural: effect vertex shader inlined (varyings evaluated per pixel) ──\n",
    );
    snippet.push_str(&top);
    for (ty, name) in &inlined {
        snippet.push_str(&format!("{ty} {};\n", inlined_local(name)));
    }
    snippet.push_str("void _we_vertex_main() {\n");
    snippet.push_str(&locals);
    snippet.push_str(&fn_body);
    if texcoord_moved {
        // ...and its texture-coordinate outputs back to vUv's orientation.
        for (ty, name) in &inlined {
            match ty.as_str() {
                _ if texcoord_spare && name == "v_TexCoord" => {
                    snippet.push_str(&format!("    {name}.y = 1.0 - {name}.y;\n"))
                }
                "vec2" => snippet.push_str(&format!("    {name}.y = 1.0 - {name}.y;\n")),
                // Projective: (z - y) / z = 1 - y / z.
                "vec3" => snippet.push_str(&format!("    {name}.y = {name}.z - {name}.y;\n")),
                "vec4" => snippet.push_str(&format!("    {name}.yw = 1.0 - {name}.yw;\n")),
                _ => {}
            }
        }
    }
    for name in &sampled_tc {
        let vec4 = all_varyings
            .iter()
            .any(|(ty, n, _)| n == name && ty == "vec4");
        let ys = if vec4 { "yw" } else { "y" };
        snippet.push_str(&format!("    {name}.{ys} = 1.0 - {name}.{ys};\n"));
    }
    snippet.push_str("}\n");
    snippet.push('\n');
    let mut snippet = snippet;
    for name in &shadowed {
        snippet = Regex::new(&format!(r"\b{name}\b"))
            .unwrap()
            .replace_all(&snippet, format!("_we_vs_{name}").as_str())
            .into_owned();
    }
    if mvp {
        snippet = Regex::new(r"\bg_ModelViewProjectionMatrix\b")
            .unwrap()
            .replace_all(
                &snippet,
                "mat4(2.0 / g_Texture0Resolution.x, 0.0, 0.0, 0.0, 0.0, 2.0 / g_Texture0Resolution.y, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0)",
            )
            .into_owned();
    }
    for (name, ty) in &retyped {
        snippet = Regex::new(&format!(r"\b{name}\b"))
            .unwrap()
            .replace_all(&snippet, format!("_we_vu_{name}").as_str())
            .into_owned();
        snippet = format!("\n#define _we_vu_{name} {ty}({name})\n{snippet}");
    }

    // The vertex code's macros end with it: a fragment `#define` of the same
    // name inside main() (3516106265's `res`) would otherwise be a redefinition.
    let snippet_macros: Vec<String> = re_define
        .captures_iter(&snippet)
        .map(|c| c[1].to_string())
        .filter(|n| Regex::new(&format!(r"(?m)^\s*#define\s+{n}\b")).unwrap().is_match(frag))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    for n in snippet_macros {
        snippet.push_str(&format!("#undef {n}\n"));
    }

    // Assemble: snippet before the fragment's main, call at the top of it.
    let fmain = Regex::new(r"\bvoid\s+main\s*\(")
        .unwrap()
        .find(frag)?
        .start();
    let fopen = fmain + frag[fmain..].find('{')?;
    let mut merged = String::with_capacity(frag.len() + snippet.len() + 64);
    merged.push_str(&frag[..fmain]);
    merged.push_str(&snippet);
    merged.push_str(&frag[fmain..=fopen]);
    merged.push_str("\n    _we_vertex_main();");
    merged.push_str(&frag[fopen + 1..]);

    let mut merged = merged.replace("gl_Position", "_we_glPosition");
    for name in &inlined_names {
        merged = Regex::new(&format!(r"\b{name}\b"))
            .unwrap()
            .replace_all(&merged, inlined_local(name).as_str())
            .into_owned();
    }
    Some((
        merged,
        inlined_names.iter().map(|s| s.to_string()).collect(),
    ))
}

/// Reproduce the installed WE `effects/transform` vertex shader's MODE 0 UV
/// convention. MODE 1 transforms geometry and deliberately remains outside this
/// fragment converter; scene geometry/translation handling must not be changed.
fn apply_builtin_transform_uv(
    frag: String,
    ctx: &WeGlslContext,
    combos: &HashMap<String, i64>,
) -> String {
    let Some(vertex) = ctx.vertex_src.as_deref() else {
        return frag;
    };
    if combos.get("MODE").copied().unwrap_or(0) != 0
        || !vertex.contains("uniform vec2 g_Offset")
        || !vertex.contains("uniform vec2 g_Scale")
        || !vertex.contains("uniform float g_Direction")
        || !vertex.contains("v_TexCoord = applyFx(v_TexCoord)")
        || !uses_word(&frag, "v_TexCoord")
    {
        return frag;
    }

    let value = |key: &str| {
        ctx.const_shader_values
            .get(key)
            .map(|v| v.get("value").unwrap_or(v))
    };
    let vector = |key: &str, default: [f64; 2]| {
        let Some(v) = value(key) else {
            return default;
        };
        if let Some(n) = v.as_f64() {
            return [n, n];
        }
        let vals: Vec<f64> = v
            .as_str()
            .unwrap_or("")
            .split_whitespace()
            .filter_map(|x| x.parse().ok())
            .collect();
        if vals.len() >= 2 {
            [vals[0], vals[1]]
        } else {
            default
        }
    };
    let scalar = |key: &str, default: f64| {
        value(key)
            .and_then(|v| v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse().ok())))
            .unwrap_or(default)
    };
    let scale = vector("scale", [1.0, 1.0]);
    let offset = vector("offset", [0.0, 0.0]);
    let angle = scalar("angle", 0.0);
    let literal = |v: f64| {
        if v.fract() == 0.0 {
            format!("{v:.1}")
        } else {
            v.to_string()
        }
    };
    let helper = format!(
        "\n// Mural: WE effects/transform MODE 0 UV semantics\n\
         vec2 _we_transform_uv(vec2 v) {{\n\
         \x20   v = rotateVec2(v - vec2(0.5), {});\n\
         \x20   return (v + vec2({}, {})) * vec2({}, {}) + vec2(0.5);\n\
         }}\n",
        literal(angle),
        literal(offset[0]),
        literal(offset[1]),
        literal(scale[0]),
        literal(scale[1]),
    );
    // A fragment that writes its texcoord (3516106265's audio bars flip
    // `v_TexCoord.y`) needs a variable, not the helper's return value.
    let writes = Regex::new(r"\bv_TexCoord\s*(\.\w+)?\s*[-+*/]?=[^=]").unwrap().is_match(&frag);
    let transformed = if writes {
        let local = replace_word(&frag, "v_TexCoord", "_we_tc");
        match Regex::new(r"\bvoid\s+main\s*\([^)]*\)\s*\{").unwrap().find(&local) {
            Some(m) => format!(
                "{}\n    vec2 _we_tc = _we_transform_uv(vUv);{}",
                &local[..m.end()],
                &local[m.end()..]
            ),
            None => replace_word(&frag, "v_TexCoord", "_we_transform_uv(vUv)"),
        }
    } else {
        replace_word(&frag, "v_TexCoord", "_we_transform_uv(vUv)")
    };
    format!("{helper}{transformed}")
}

// ── Array-varying (blur tap-coordinate) reconstruction ──────────────────────────

/// Material uniforms whose scene value is a SceneScript
/// (`constantshadervalues: {"<material>": {"script": "...", "value": v}}`),
/// as uniform name → script source. Scans the fragment and vertex shaders'
/// annotated uniform declarations to map material names to uniforms.
pub fn scripted_material_uniforms(frag_src: &str, ctx: &WeGlslContext) -> HashMap<String, String> {
    material_uniform_values(frag_src, ctx)
        .into_iter()
        .filter_map(|(u, v)| Some((u, v.get("script")?.as_str()?.to_string())))
        .collect()
}

/// WE's `g_UserAlpha` is a material constant (`// {"material":"alpha"}`) that
/// effects like `opacity` fade with, often animated (2790037906's intro fades a
/// blurred composition layer out over ten seconds). The harness owns
/// `g_UserAlpha` as the layer's opacity, so when the scene sets the material
/// value, the effect reads `g_UserAlpha * g_MaterialAlpha` and the material
/// value becomes the `g_MaterialAlpha` property (static, animated or scripted).
pub fn material_user_alpha(src: &str, values: &HashMap<String, JsonValue>) -> String {
    let re =
        Regex::new(r#"(?m)^(\s*uniform\s+float\s+)g_UserAlpha(\s*;\s*//\s*(\{.*\})\s*)$"#).unwrap();
    let Some(c) = re.captures(src) else {
        return src.to_string();
    };
    let set = serde_json::from_str::<JsonValue>(c[3].trim_end_matches('\r'))
        .ok()
        .and_then(|m| m.get("material")?.as_str().map(str::to_string))
        .is_some_and(|k| values.contains_key(&k));
    if !set {
        return src.to_string();
    }
    let decl = format!("{}g_MaterialAlpha{}", &c[1], &c[2]);
    let (start, end) = (c.get(0).unwrap().start(), c.get(0).unwrap().end());
    let body = Regex::new(r"\bg_UserAlpha\b")
        .unwrap()
        .replace_all(&src[end..], "(g_UserAlpha * g_MaterialAlpha)");
    format!("{}{}{}", &src[..start], decl, body)
}

/// Uniform name → keyframe track, for material values that are WE timeline
/// animations. Only tracks whose channel count fits the uniform's property
/// (1 for a slider, 3 for a colour) are kept; `props` are the extracted ones.
pub fn animated_material_uniforms(
    frag_src: &str,
    ctx: &WeGlslContext,
    props: &HashMap<String, crate::wallpaper::manifest::PropertyDef>,
) -> HashMap<String, crate::wallpaper::manifest::KeyframeTrack> {
    use crate::wallpaper::manifest::PropertyDef;
    material_uniform_values(frag_src, ctx)
        .into_iter()
        .filter_map(|(u, v)| {
            let track = super::animation::parse_we_animation(v)?;
            let want = match props.get(&u)? {
                PropertyDef::Slider { .. } => 1,
                PropertyDef::Color { .. } => 3,
                _ => return None,
            };
            (track.channels.len() == want).then_some((u, track))
        })
        .collect()
}

/// The scene's material value for each annotated material uniform of the
/// fragment and vertex shaders that has one (an object: scripted, animated
/// or user-bound), first declaration wins.
fn material_uniform_values<'a>(
    frag_src: &str,
    ctx: &'a WeGlslContext,
) -> Vec<(String, &'a JsonValue)> {
    let mut out: Vec<(String, &JsonValue)> = Vec::new();
    if !ctx.const_shader_values.values().any(|v| v.is_object()) {
        return out;
    }
    let re = Regex::new(r#"(?m)^\s*uniform\s+\w+\s+(\w+)\s*;\s*//\s*(\{.*\})\s*$"#).unwrap();
    let sources = [Some(frag_src), ctx.vertex_src.as_deref()];
    for src in sources.into_iter().flatten() {
        for c in re.captures_iter(src) {
            let Ok(meta) = serde_json::from_str::<JsonValue>(c[2].trim_end_matches('\r')) else {
                continue;
            };
            let Some(mat) = meta.get("material").and_then(|v| v.as_str()) else {
                continue;
            };
            let Some(v) = ctx.const_shader_values.get(mat).filter(|v| v.is_object()) else {
                continue;
            };
            if !out.iter().any(|(u, _)| u == &c[1]) {
                out.push((c[1].to_string(), v));
            }
        }
    }
    out
}

/// Annotated material uniform declarations of a vertex shader that the
/// fragment does not declare itself, one per line.
fn vertex_material_uniforms(vertex_src: &str, frag: &str) -> String {
    let re = Regex::new(r#"(?m)^\s*uniform\s+\w+\s+(\w+)\s*;\s*//\s*\{.*"material".*$"#).unwrap();
    let mut out = String::new();
    for c in re.captures_iter(vertex_src) {
        let name = &c[1];
        // The preamble already declares WE's known globals (g_Scale, ...).
        if WE_KNOWN_GLOBALS.iter().any(|(g, ..)| *g == name) {
            continue;
        }
        let declared = Regex::new(&format!(r"(?m)^\s*uniform\s+\w+\s+{name}\b")).unwrap();
        if !declared.is_match(frag) {
            out.push_str(c[0].trim().trim_end_matches('\r'));
            out.push('\n');
        }
    }
    out
}

/// Detect array varying declarations like `varying vec2 v_TexCoord[4];`.
/// Returns `(name, glsl_type, count)` for each.
fn detect_array_varyings(src: &str) -> Vec<(String, String, usize)> {
    let re =
        Regex::new(r"(?m)^\s*varying\s+(vec[234]|float)\s+(\w+)\s*\[\s*(\d+)\s*\]\s*;").unwrap();
    re.captures_iter(src)
        .filter_map(|c| {
            let ty = c.get(1)?.as_str().to_string();
            let name = c.get(2)?.as_str().to_string();
            let n: usize = c.get(3)?.as_str().parse().ok()?;
            Some((name, ty, n))
        })
        .collect()
}

/// Build a local-array declaration + per-tap initialisation block and splice it
/// in at the top of `main()`. The taps come from the matching vertex shader when
/// available, else a centre-sampling fallback (compiles, no blur).
fn inject_array_varying_init(
    body: &str,
    varyings: &[(String, String, usize)],
    ctx: &WeGlslContext,
    combos: &HashMap<String, i64>,
) -> String {
    let mut block = String::from(
        "\n    // Mural: array-varying tap coords reconstructed from the vertex shader\n",
    );
    for (name, ty, k) in varyings {
        // The preamble may stub the same name as a non-array `#define`.
        block.push_str(&format!("#undef {name}\n    {ty} {name}[{k}];\n"));
    }
    let init = ctx
        .vertex_src
        .as_deref()
        .and_then(|v| extract_vertex_array_init(v, varyings, combos))
        .unwrap_or_else(|| fallback_array_init(varyings));
    block.push_str(&init);
    inject_into_main(body, &block)
}

/// Pull the statements that compute the array varyings out of the vertex shader's
/// `main()` and translate them into fragment space. `None` if no such statements.
fn extract_vertex_array_init(
    vertex_src: &str,
    varyings: &[(String, String, usize)],
    combos: &HashMap<String, i64>,
) -> Option<String> {
    let assets_dir = super::assets::find_we_assets_dir();
    let (vsrc, _) = super::assets::resolve_includes(
        vertex_src,
        std::path::Path::new("."),
        assets_dir.as_deref(),
    );
    let mut vcombos = parse_combo_defaults(&vsrc);
    for (k, v) in combos {
        vcombos.insert(k.clone(), *v);
    }
    let vsrc = evaluate_preprocessor(&vsrc, &vcombos);

    let main_pos = vsrc.find("void main")?;
    let open = main_pos + vsrc[main_pos..].find('{')?;
    let mut depth = 0i32;
    let mut close = None;
    for (i, ch) in vsrc[open..].char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(open + i);
                    break;
                }
            }
            _ => {}
        }
    }
    let main_body = &vsrc[open + 1..close?];

    let names: Vec<&str> = varyings.iter().map(|(n, _, _)| n.as_str()).collect();
    let mut out = String::new();
    let mut kept_assignment = false;
    for raw in main_body.lines() {
        let t = raw.trim();
        if t.is_empty() || t.starts_with("//") || t.starts_with('#') {
            continue;
        }
        if t.contains("gl_Position")
            || t.starts_with("varying ")
            || t.starts_with("attribute ")
            || t.starts_with("uniform ")
            || t.starts_with("precision ")
        {
            continue;
        }
        let translated = translate_vertex_stmt_for_frag(t);
        let assigns_array = names.iter().any(|n| translated.contains(&format!("{n}[")));
        let is_local_decl = ["vec2 ", "vec3 ", "vec4 ", "float ", "mat2 ", "mat3 "]
            .iter()
            .any(|p| translated.starts_with(p));
        if assigns_array || is_local_decl {
            out.push_str("    ");
            out.push_str(&translated);
            if !translated.ends_with(';') {
                out.push(';');
            }
            out.push('\n');
            if assigns_array {
                kept_assignment = true;
            }
        }
    }
    kept_assignment.then_some(out)
}

/// Minimal identifier remap for vertex statements inlined into a fragment.
/// (The full `remap_line` is fragment-specific; vertex attributes differ.)
fn translate_vertex_stmt_for_frag(stmt: &str) -> String {
    let mut s = stmt.to_string();
    s = replace_word(&s, "a_TexCoord", "vUv");
    s = replace_word(&s, "a_Position", "vec3(vUv, 0.0)");
    s = replace_word(&s, "g_TexelSize", "(1.0/iResolution)");
    s = replace_word(&s, "g_Time", "iTime");
    s = replace_word(&s, "CAST4", "vec4");
    s = replace_word(&s, "CAST3", "vec3");
    s = replace_word(&s, "CAST2", "vec2");
    s = collapse_texres_swizzle(s);
    s
}

/// Fix WE-global swizzles that don't match the dimensions our converter declares.
///
/// - `g_TextureNResolution` is a vec4 in WE (`.xy` and `.zw` both carry the
///   texture dimensions) but the harness provides it as a vec2 → collapse
///   `.zw`→`.xy`, `.z`→`.x`, `.w`→`.y`.
/// - `g_Scale` is declared scalar `float` (see WE_KNOWN_GLOBALS), but blur
///   shaders read it as a vec2 (`g_Scale.x`/`.y`) → replace those with the
///   scalar `g_Scale` (blur scale is isotropic in practice).
fn collapse_texres_swizzle(mut s: String) -> String {
    for i in 0..=7 {
        let base = format!("g_Texture{i}Resolution");
        s = s.replace(&format!("{base}.zw"), &format!("{base}.xy"));
        s = s.replace(&format!("{base}.z"), &format!("{base}.x"));
        s = s.replace(&format!("{base}.w"), &format!("{base}.y"));
    }
    s = s.replace("g_Scale.xy", "vec2(g_Scale)");
    s = s.replace("g_Scale.x", "g_Scale");
    s = s.replace("g_Scale.y", "g_Scale");
    s
}

/// Fallback tap init when the vertex shader is unavailable: every tap samples the
/// layer centre. The shader compiles and renders the source (without the blur).
fn fallback_array_init(varyings: &[(String, String, usize)]) -> String {
    let mut s = String::new();
    for (name, _, k) in varyings {
        for i in 0..*k {
            s.push_str(&format!("    {name}[{i}] = vUv;\n"));
        }
    }
    s
}

/// Splice `block` in immediately after the opening brace of `void main`.
/// WE varyings are writable in the fragment stage (3354366708's
/// geometric_transform bends `v_TexCoord` in place); `vUv` is a GLSL ES 3
/// input and is not. When main() writes it, main() and everything after it
/// read a global copy instead: the input is captured by a helper declared
/// before the redirecting `#define`, so earlier macros (`v_PixelCoord`) see
/// the bent coordinates too.
fn writable_uv(body: &str) -> String {
    let Some(main_pos) = Regex::new(r"\bvoid\s+main\s*\(")
        .unwrap()
        .find(body)
        .map(|m| m.start())
    else {
        return body.to_string();
    };
    let writes =
        Regex::new(r"\bvUv\s*(\.\s*[xyrgst]{1,2}|\[\s*\d\s*\])?\s*([-+*/]?=[^=]|\+\+|--)").unwrap();
    if !writes.is_match(&body[main_pos..]) {
        return body.to_string();
    }
    let head = "vec2 _we_inputUv() { return vUv; }\nvec2 _we_uv;\n#define vUv _we_uv\n";
    let rest = inject_into_main(&body[main_pos..], "\n_we_uv = _we_inputUv();\n");
    format!("{}{head}{rest}", &body[..main_pos])
}

fn inject_into_main(body: &str, block: &str) -> String {
    if let Some(main_pos) = body.find("void main") {
        if let Some(rel) = body[main_pos..].find('{') {
            let at = main_pos + rel + 1;
            let mut result = String::with_capacity(body.len() + block.len());
            result.push_str(&body[..at]);
            result.push_str(block);
            result.push_str(&body[at..]);
            return result;
        }
    }
    body.to_string()
}

// ── Identifier remapping ──────────────────────────────────────────────────────

fn remap_line(line: &str, skip_texcoord: bool) -> String {
    // WE shaders often `#define iResolution` from g_TexelSize/g_Resolution to get
    // the screen size in pixels. The harness already provides `iResolution` as a
    // `uniform vec2`, and both those globals remap to `iResolution` below — so
    // keeping the define yields a self-referential macro that fails to compile.
    // Drop such defines; the uniform already carries the right value.
    {
        let t = line.trim_start();
        if let Some(rest) = t.strip_prefix("#define iResolution") {
            let is_name_end = !rest.starts_with(|c: char| c.is_alphanumeric() || c == '_');
            let is_self_ref = line.contains("g_TexelSize") || line.contains("g_Resolution");
            if is_name_end && is_self_ref {
                return String::new();
            }
        }
    }
    let mut s = line.to_string();

    // Remap sampler references g_TextureN → iChannelN, but never the resolution
    // uniforms g_TextureNResolution (provided by the harness as-is).
    for i in (0..=9usize).rev() {
        let from = format!("g_Texture{}", i);
        // Skip when followed by "Resolution" (handled via word boundaries below).
        if s.contains(&format!("{from}Resolution")) {
            // Temporarily shield the resolution token, remap the sampler, restore.
            let shield = format!("\u{1}TR{i}\u{1}");
            s = s.replace(&format!("{from}Resolution"), &shield);
            s = s.replace(&from, &format!("iChannel{}", i));
            s = s.replace(&shield, &format!("{from}Resolution"));
        } else {
            s = s.replace(&from, &format!("iChannel{}", i));
        }
    }

    s = replace_word(&s, "g_Time", "iTime");
    s = replace_word(&s, "g_Resolution", "iResolution");
    s = replace_word(&s, "g_TexelSize", "(1.0/iResolution)");
    s = replace_word(&s, "g_ModelViewProjectionMatrix", "mat4(1.0)");
    s = replace_word(&s, "g_EffectTextureProjectionMatrix", "mat4(1.0)");
    s = replace_word(&s, "g_EffectTextureProjectionMatrixInverse", "mat4(1.0)");
    s = replace_word(&s, "g_EffectModelViewProjectionMatrix", "mat4(1.0)");
    s = replace_word(&s, "g_LayerModelMatrix", "mat4(1.0)");
    s = replace_word(&s, "g_ModelMatrix", "mat4(1.0)");
    s = replace_word(&s, "g_PointerPosition", "(iMouse/iResolution)");
    s = replace_word(&s, "g_PointerPositionLast", "(iMouse/iResolution)");
    s = replace_word(&s, "g_PointerState", "vec4(iMouse/iResolution, 0.0, 0.0)");
    // WE fragment shaders read `gl_Position` as the interpolated clip-space
    // vertex position; for a fullscreen quad that is vUv*2-1. Without this the
    // identifier is undeclared in a fragment shader (`noise(gl_Position.xy)`).
    s = replace_word(&s, "gl_Position", "vec4(vUv * 2.0 - 1.0, 0.0, 1.0)");
    s = replace_word(&s, "g_Frametime", "(1.0/60.0)");
    s = replace_word(&s, "g_Screen", "iResolution");
    s = replace_word(&s, "g_ModelViewProjectionMatrix", "mat4(1.0)");
    s = replace_word(&s, "g_ModelViewProjectionMatrixInverse", "mat4(1.0)");
    s = replace_word(&s, "g_EffectTextureProjectionMatrix", "mat4(1.0)");
    s = replace_word(&s, "g_EffectTextureProjectionMatrixInverse", "mat4(1.0)");
    s = replace_word(&s, "g_EffectModelViewProjectionMatrix", "mat4(1.0)");
    s = replace_word(&s, "g_LayerModelMatrix", "mat4(1.0)");
    s = replace_word(&s, "g_ModelMatrix", "mat4(1.0)");

    // When v_TexCoord is an array varying (blur tap coords), keep it as-is — it's
    // reconstructed as a local array in main(). Otherwise collapse it to vUv.
    if !skip_texcoord {
        // 3-4 component swizzles first (`v_TexCoord.xyxy` used to become `vUvxy`):
        // z/w alias x/y, as for `.zw` below.
        s = Regex::new(r"\bv_TexCoord\.([xyzw]{3,4})\b")
            .unwrap()
            .replace_all(&s, |c: &regex::Captures| {
                format!("vUv.{}", c[1].replace('z', "x").replace('w', "y"))
            })
            .into_owned();
        s = s.replace("v_TexCoord.xy", "vUv");
        // .zw is typically an adjusted UV for an alternate texture space (e.g. depth map).
        // For fullscreen rendering all textures share the same UV space → vUv.
        s = s.replace("v_TexCoord.zw", "vUv");
        // Individual component access: map to vUv components to avoid vec2 swizzle errors.
        s = s.replace("v_TexCoord.z", "vUv.x");
        s = s.replace("v_TexCoord.w", "vUv.y");
        s = replace_word(&s, "v_TexCoord", "vUv");
    }

    s = s.replace("texSample2DLod(", "texture2DLod(");
    s = s.replace("texSample2DGrad(", "texture2DGradEXT(");
    s = s.replace("texSample2D(", "texture2D(");

    s = replace_word(&s, "CAST4", "vec4");
    s = replace_word(&s, "CAST3", "vec3");
    s = replace_word(&s, "CAST2", "vec2");

    // g_TextureNResolution.zw → .xy (harness provides it as vec2, not vec4).
    s = collapse_texres_swizzle(s);

    s
}

/// Whether `word` occurs in `s` as a whole identifier (so `_we_v_X` from
/// vertex inlining does not count as a use of the `v_X` stub).
fn uses_word(s: &str, word: &str) -> bool {
    replace_word(s, word, "\u{1}") != s
}

fn replace_word(s: &str, from: &str, to: &str) -> String {
    let mut result = String::with_capacity(s.len());
    let bytes = s.as_bytes();
    let flen = from.len();
    let mut i = 0;

    while i < bytes.len() {
        if s[i..].starts_with(from) {
            let before_ok =
                i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
            let after = i + flen;
            let after_ok = after >= bytes.len()
                || !(bytes[after].is_ascii_alphanumeric() || bytes[after] == b'_');
            if before_ok && after_ok {
                result.push_str(to);
                i += flen;
                continue;
            }
        }
        // Copy one whole character (byte-wise slicing breaks on non-ASCII).
        let ch = s[i..].chars().next().unwrap();
        result.push(ch);
        i += ch.len_utf8();
    }
    result
}

// ── COMBO directive parser ────────────────────────────────────────────────────

/// Mural uploads textures bottom row first (v = 0 at the image bottom), WE top
/// row first. A shader that addresses a LUT by absolute texture position
/// (Breaking the Clouds 3415190399's lut_loader) reads the mirrored row unless
/// its `LUT_FLIP_Y` option, which mirrors that position, is inverted.
fn invert_lut_flip_y(combos: &mut HashMap<String, i64>) {
    if let Some(v) = combos.get_mut("LUT_FLIP_Y") {
        *v = i64::from(*v == 0);
    }
}

pub(super) fn parse_combo_defaults(src: &str) -> HashMap<String, i64> {
    let re =
        Regex::new(r#"// \[COMBO\] \{[^}]*"combo"\s*:\s*"([^"]+)"[^}]*"default"\s*:\s*(-?\d+)"#)
            .unwrap();
    let re_rev =
        Regex::new(r#"// \[COMBO\] \{[^}]*"default"\s*:\s*(-?\d+)[^}]*"combo"\s*:\s*"([^"]+)""#)
            .unwrap();

    let mut map = HashMap::new();
    for line in src.lines() {
        if let Some(caps) = re.captures(line) {
            let name = caps[1].to_string();
            let val: i64 = caps[2].parse().unwrap_or(0);
            map.insert(name, val);
        } else if let Some(caps) = re_rev.captures(line) {
            let val: i64 = caps[1].parse().unwrap_or(0);
            let name = caps[2].to_string();
            map.insert(name, val);
        }
    }
    map
}

/// Scan a shader source for `uniform sampler2D g_TextureN; // {"default":"ASSET_PATH"}`
/// annotations on unassigned texture slots.
///
/// Returns a map of slot → asset path for slots that:
/// - have a `"default"` annotation in their comment, AND
/// - are not in `assigned_slots` (no texture already bound)
///
/// Callers can then extract those assets from WE globals and assign them as inputs.
pub(super) fn extract_default_texture_assets(
    src: &str,
    assigned_slots: &[bool],
) -> HashMap<u8, String> {
    let re =
        Regex::new(r#"uniform\s+sampler2D\s+g_Texture(\d+)\s*;\s*//.*"default"\s*:\s*"([^"]+)""#)
            .unwrap();

    let mut map = HashMap::new();
    for line in src.lines() {
        if let Some(caps) = re.captures(line) {
            let slot: usize = caps[1].parse().unwrap_or(999);
            if slot > 7 {
                continue;
            }
            let assigned = assigned_slots.get(slot).copied().unwrap_or(false);
            if !assigned {
                let default_path = caps[2].to_string();
                // Skip WE render-target references (e.g. "_rt_FullFrameBuffer") —
                // those are internal FBOs that can't be loaded from disk.
                if !default_path.starts_with("_rt_") {
                    map.insert(slot as u8, default_path);
                }
            }
        }
    }
    map
}

// ── Context helpers ───────────────────────────────────────────────────────────

fn derive_texture_combos(src: &str, assigned_slots: &[bool], combos: &mut HashMap<String, i64>) {
    let re = Regex::new(r#"uniform\s+sampler2D\s+g_Texture(\d+)\s*;[^/]*//"#).unwrap();
    let re_combo = Regex::new(r#""combo"\s*:\s*"([^"]+)""#).unwrap();

    for line in src.lines() {
        if let Some(caps) = re.captures(line) {
            let slot: usize = caps[1].parse().unwrap_or(999);
            let assigned = assigned_slots.get(slot).copied().unwrap_or(false);
            if let Some(cc) = re_combo.captures(line) {
                let combo_name = cc[1].to_string();
                if assigned {
                    // Slot has a texture: enable the combo (but don't override an explicit override).
                    combos.entry(combo_name).or_insert(1);
                } else {
                    // Slot has no texture: force the combo OFF regardless of its default value.
                    // This prevents shaders like godrays_downsample2 from sampling an unbound
                    // iChannel (black texture) and producing zero-alpha output for every pixel.
                    combos.insert(combo_name, 0);
                }
            }
        }
    }
}

/// A user property bound to an angle uniform (`"conversion":"rad2deg"`)
/// holds the degrees its slider shows; the shader takes radians
/// (2866924725's ripple direction is 90, the snapshot 1.5707963).
fn user_value_in_shader_units(decl: &str, scene_val: &serde_json::Value) -> serde_json::Value {
    let rad2deg = Regex::new(r#""conversion"\s*:\s*"rad2deg""#).unwrap();
    match (
        scene_val.get("user"),
        scene_val.get("value").and_then(|v| v.as_f64()),
    ) {
        (Some(_), Some(deg)) if rad2deg.is_match(decl) => {
            serde_json::json!(deg.to_radians())
        }
        _ => scene_val.clone(),
    }
}

fn apply_const_shader_value(mut prop: PropertyDef, scene_val: &serde_json::Value) -> PropertyDef {
    // Scripted ({"script": ..., "value": v}) and user-bound ({"user": ...,
    // "value": v}) values carry their starting value in "value".
    let scene_val = scene_val.get("value").unwrap_or(scene_val);
    match &mut prop {
        PropertyDef::Slider { default, .. } => {
            if let Some(v) = scene_val
                .as_f64()
                .or_else(|| scene_val.as_str().and_then(|s| s.parse().ok()))
            {
                *default = v;
            }
        }
        PropertyDef::Toggle { default, .. } => {
            if let Some(v) = scene_val.as_bool() {
                *default = v;
            } else if let Some(v) = scene_val.as_f64() {
                *default = v != 0.0;
            }
        }
        PropertyDef::Color { default, .. } => {
            if let Some(s) = scene_val.as_str() {
                if let Some(hex) = we_rgb_to_hex(s) {
                    *default = hex;
                }
            }
        }
        _ => {}
    }
    prop
}

// ── Preprocessor evaluator ────────────────────────────────────────────────────

/// Remove `/* */` comments, keeping their newlines (so line numbers hold) and
/// every `//` comment (uniform annotations live there).
fn strip_block_comments(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    let mut rest = src;
    while let Some(i) = rest.find(['/']) {
        let (head, tail) = rest.split_at(i);
        out.push_str(head);
        if tail.starts_with("//") {
            let end = tail.find('\n').unwrap_or(tail.len());
            out.push_str(&tail[..end]);
            rest = &tail[end..];
        } else if let Some(body) = tail.strip_prefix("/*") {
            let end = body.find("*/").map(|e| e + 2).unwrap_or(body.len());
            out.extend(body[..end].chars().filter(|&c| c == '\n'));
            out.push(' ');
            rest = &body[end..];
        } else {
            out.push('/');
            rest = &tail[1..];
        }
    }
    out.push_str(rest);
    out
}

pub(super) fn evaluate_preprocessor(src: &str, combos: &HashMap<String, i64>) -> String {
    // A directive inside a block comment is not a directive: 2862539849's
    // gaussian.frag comments out `/*#if KERNEL == 1 ... #endif*/`, whose
    // stray `#endif`s closed nothing and dropped the rest of the shader.
    let stripped = strip_block_comments(src);
    let src = stripped.as_str();
    struct Frame {
        parent_active: bool,
        any_branch_taken: bool,
    }

    // Track symbols defined via #define so that include guards (#ifndef FOO_H)
    // work correctly when the same header is inlined more than once.
    let mut defined: std::collections::HashSet<String> = std::collections::HashSet::new();
    // Pre-seed with combo names that have non-zero values.
    for (k, v) in combos {
        if *v != 0 {
            defined.insert(k.clone());
        }
    }

    // Integer-valued symbols for condition evaluation: combos plus any
    // `#define NAME <int>` encountered. WE shaders define named option constants
    // (`#define BOTTOM 0`, `#define TOP 1`) and branch on `#if SHAPE == TOP`, so
    // both sides of a comparison must resolve through this map.
    let mut vals: std::collections::HashMap<String, i64> = combos.clone();

    let mut output: Vec<&str> = Vec::new();
    let mut stack: Vec<Frame> = Vec::new();
    let mut active = true;

    for line in src.lines() {
        let t = line.trim();

        if let Some(rest) = t.strip_prefix("#define ") {
            // Track the defined symbol (first token of the rest).
            let mut toks = rest.split_whitespace();
            let symbol = toks.next().unwrap_or("");
            if active && !symbol.is_empty() {
                defined.insert(symbol.to_string());
                // Record an integer value (e.g. `#define TOP 1`) for #if resolution.
                if let Some(v) = toks.next().and_then(|s| s.parse::<i64>().ok()) {
                    vals.insert(symbol.to_string(), v);
                }
            }
            // Emit the line only when in an active block — the GLSL compiler
            // needs to see #define constants (e.g. #define MAX_SAMPLES 64).
            // Bare include-guard defines (#define FOO_H with no value) are
            // harmless to emit and correct to track.
            if active {
                output.push(line);
            }
        } else if let Some(rest) = t.strip_prefix("#undef ") {
            let symbol = rest.split_whitespace().next().unwrap_or("");
            if active && !symbol.is_empty() {
                defined.remove(symbol);
            }
            // #undef is consumed here; don't pass to GLSL compiler.
        } else if let Some(rest) = t.strip_prefix("#if ") {
            let taken = active && eval_condition(rest.trim(), &vals);
            stack.push(Frame {
                parent_active: active,
                any_branch_taken: taken,
            });
            active = taken;
        } else if let Some(rest) = t.strip_prefix("#ifdef ") {
            let sym = rest.trim();
            let cond = defined.contains(sym) || combos.get(sym).copied().unwrap_or(0) != 0;
            let taken = active && cond;
            stack.push(Frame {
                parent_active: active,
                any_branch_taken: taken,
            });
            active = taken;
        } else if let Some(rest) = t.strip_prefix("#ifndef ") {
            let sym = rest.trim();
            let cond = !defined.contains(sym) && combos.get(sym).copied().unwrap_or(0) == 0;
            let taken = active && cond;
            stack.push(Frame {
                parent_active: active,
                any_branch_taken: taken,
            });
            active = taken;
        } else if let Some(rest) = t.strip_prefix("#elif ") {
            if let Some(frame) = stack.last_mut() {
                if frame.parent_active && !frame.any_branch_taken {
                    let cond = eval_condition(rest.trim(), &vals);
                    if cond {
                        frame.any_branch_taken = true;
                    }
                    active = cond;
                } else {
                    active = false;
                }
            }
        } else if t == "#else"
            || t.starts_with("#else ")
            || t.starts_with("#else\t")
            || t.starts_with("#else/")
        {
            if let Some(frame) = stack.last_mut() {
                active = frame.parent_active && !frame.any_branch_taken;
                if active {
                    frame.any_branch_taken = true;
                }
            }
        } else if t == "#endif"
            || t.starts_with("#endif ")
            || t.starts_with("#endif\t")
            || t.starts_with("#endif/")
        {
            if let Some(frame) = stack.pop() {
                active = frame.parent_active;
            }
        } else if active {
            output.push(line);
        }
    }

    output.join("\n")
}

fn eval_condition(cond: &str, vals: &HashMap<String, i64>) -> bool {
    // Resolve a token to an int: a known combo/define name, else an integer
    // literal, else 0. This is what lets `#if SHAPE == TOP` work when the shader
    // does `#define TOP 1` — both operands resolve through the same map.
    fn resolve(tok: &str, vals: &HashMap<String, i64>) -> i64 {
        let t = tok.trim().trim_matches(|c| c == '(' || c == ')').trim();
        if let Some(v) = vals.get(t) {
            return *v;
        }
        t.parse::<i64>().unwrap_or(0)
    }
    let cond = cond.trim();
    // WE writes trailing comments on condition lines (`#if TYPE == 4 // Cutout …`).
    // Without stripping them, `resolve` sees `"4 // Cutout…"`, fails to parse it
    // as an int, and falls back to 0 — so `TYPE == 4` matches TYPE==0 and every
    // `#if TYPE == N // comment` block is taken (the `offset` redefinition bug).
    let cond = cond.split("//").next().unwrap_or(cond).trim();
    // Boolean combinations (precedence: && binds tighter than ||). WE shaders use
    // e.g. `#if SHAPE == CIRCLE_INNER || SHAPE == CIRCLE_OUTER`.
    if cond.contains("||") {
        return cond.split("||").any(|c| eval_condition(c, vals));
    }
    if cond.contains("&&") {
        return cond.split("&&").all(|c| eval_condition(c, vals));
    }
    if let Some((lhs, rhs)) = cond.split_once("==") {
        return resolve(lhs, vals) == resolve(rhs, vals);
    }
    if let Some((lhs, rhs)) = cond.split_once("!=") {
        return resolve(lhs, vals) != resolve(rhs, vals);
    }
    // Relational: 3235948233's auto_sway declares its uniforms and helpers
    // under `#if AA_VERSION >= 2`, `#if NODE_COUNT >= 3`; read as a bare
    // name, those were always false and the shader lost its declarations.
    for (op, test) in [
        (">=", i64::ge as fn(&i64, &i64) -> bool),
        ("<=", i64::le),
        (">", i64::gt),
        ("<", i64::lt),
    ] {
        if let Some((lhs, rhs)) = cond.split_once(op) {
            return test(&resolve(lhs, vals), &resolve(rhs, vals));
        }
    }
    if let Some(name) = cond.strip_prefix('!') {
        return resolve(name, vals) == 0;
    }
    resolve(cond, vals) != 0
}

// ── GLSL ES 1.00 int/float arithmetic fixer ───────────────────────────────────

fn strip_glsl_comments(src: &str) -> String {
    let bytes = src.as_bytes();
    let n = bytes.len();
    let mut out = Vec::with_capacity(n);
    let mut i = 0;
    while i < n {
        if i + 1 < n && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            i += 2;
            while i < n && bytes[i] != b'\n' {
                i += 1;
            }
        } else if i + 1 < n && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            i += 2;
            while i < n {
                if i + 1 < n && bytes[i] == b'*' && bytes[i + 1] == b'/' {
                    i += 2;
                    break;
                }
                if bytes[i] == b'\n' {
                    out.push(b'\n');
                }
                i += 1;
            }
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| src.to_string())
}

/// Move preprocessor lines found inside function bodies to just before the
/// function. The `glsl` parser only accepts directives at the top level; after
/// `#if` evaluation only `#define`/`#undef` remain, which act from that point on
/// either way (barring a redefinition between the two positions).
fn hoist_body_directives(src: &str) -> String {
    let lines: Vec<&str> = src.lines().collect();
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    let mut depth = 0i32;
    let mut fn_start = 0usize; // index in `out` where the current top-level item began
    for line in lines {
        let t = line.trim_start();
        if depth > 0 && t.starts_with('#') {
            out.insert(fn_start, line.to_string());
            fn_start += 1;
            continue;
        }
        if depth == 0 && !t.is_empty() && !t.starts_with('#') && !t.starts_with('}') {
            // Remember where a top-level item (signature) starts, unless we are
            // still on the same item (signature split over lines).
            let prev = out
                .last()
                .map(|l| l.trim_end().to_string())
                .unwrap_or_default();
            if prev.is_empty()
                || prev.ends_with(';')
                || prev.ends_with('}')
                || prev.starts_with('#')
            {
                fn_start = out.len();
            }
        }
        for c in line.chars() {
            match c {
                '{' => depth += 1,
                '}' => depth = (depth - 1).max(0),
                _ => {}
            }
        }
        out.push(line.to_string());
    }
    out.join("\n")
}

fn try_ast_int_float_fix(body: &str, extra_globals: &[(String, String)]) -> Option<String> {
    let no_comments = strip_glsl_comments(body);
    let normalized = hoist_body_directives(&no_comments.replace("\r\n", "\n"));
    // Spell HLSL types as GLSL before the type-aware pass: it cannot infer a
    // `float2` (a macro in the preamble), so `float2 n = scalar;` kept its
    // missing broadcast and still failed to compile (2447343693).
    let normalized = rename_hlsl_types(&normalized);

    use glsl::parser::Parse;
    let mut tu = match TranslationUnit::parse(&normalized) {
        Ok(tu) => tu,
        Err(e) => {
            if std::env::var_os("MURAL_AST_DEBUG").is_some() {
                eprintln!(
                    "[ast-parse-fail] {}",
                    e.to_string().lines().next().unwrap_or("")
                );
            }
            return None;
        }
    };
    if std::env::var_os("MURAL_AST_DEBUG").is_some() {
        eprintln!("[ast-parse-ok]");
    }

    let mut fixer = IntFloatFixer;
    tu.visit_mut(&mut fixer);
    // Then make WE's implicit conversions explicit (type-aware; see typefix.rs).
    super::typefix::TypeFixer::run_with_globals(&mut tu, extra_globals);

    let mut output = String::new();
    glsl::transpiler::glsl::show_translation_unit(&mut output, &tu);

    let re = Regex::new(r"(\d)\.([^0-9.eEa-zA-Z_])").unwrap();
    let pass1 = re.replace_all(&output, "${1}.0${2}").into_owned();
    let pass2 = re.replace_all(&pass1, "${1}.0${2}").into_owned();
    let re_eof = Regex::new(r"(\d)\.$").unwrap();
    let final_out = re_eof.replace_all(&pass2, "${1}.0").into_owned();

    Some(final_out)
}

struct IntFloatFixer;

impl VisitorMut for IntFloatFixer {
    fn visit_expr(&mut self, e: &mut Expr) -> Visit {
        match e {
            Expr::Binary(op, left, right) if matches!(op, BinaryOp::Mult | BinaryOp::Div) => {
                if let Expr::IntConst(n) = left.as_ref() {
                    let f = *n as f32;
                    *left = Box::new(Expr::FloatConst(f));
                }
                if let Expr::IntConst(n) = right.as_ref() {
                    let f = *n as f32;
                    *right = Box::new(Expr::FloatConst(f));
                }
            }

            Expr::FunCall(FunIdentifier::Identifier(name), args) => {
                if is_float_returning_builtin(name.as_str()) {
                    for arg in args.iter_mut() {
                        if let Expr::IntConst(n) = arg {
                            *arg = Expr::FloatConst(*n as f32);
                        }
                    }
                }
                // GLSL ES has `max(genType, float)`/`min(genType, float)` but not
                // the scalar-first form. These are commutative, so swap when the
                // first arg is a scalar literal and the second is not:
                // `max(0.0, v)` → `max(v, 0.0)`.
                if matches!(name.as_str(), "max" | "min") && args.len() == 2 {
                    if is_scalar_literal_expr(&args[0]) && !is_scalar_literal_expr(&args[1]) {
                        args.swap(0, 1);
                    }
                }
            }
            _ => {}
        }
        Visit::Children
    }
}

/// A value-returning function whose every `#if` branch was compiled out is
/// empty; fxc accepts that, GLSL does not (3019043758's `ShadowMask` with
/// SHADOWMASK 0, never called). Return zero.
fn return_from_empty_functions(src: &str) -> String {
    let re = Regex::new(
        r"(?m)^(\s*(float|int|vec[234]|ivec[234]|mat[234])\s+\w+\s*\([^)]*\)\s*\{)\s*\}",
    )
    .unwrap();
    re.replace_all(src, |c: &regex::Captures| {
        let zero = if c[2].starts_with('i') { format!("{}(0)", &c[2]) } else { format!("{}(0.0)", &c[2]) };
        format!("{} return {zero}; }}", &c[1])
    })
    .into_owned()
}

/// HLSL/GLSL 4.2 `T a[N] = { x, y };` is not GLSL ES; spell it `T[N](x, y)`
/// (2862539849 bokeh_blur's `const vec2 kernel[kernelSampleCount] = {..};`).
fn brace_array_initializers_to_constructors(src: &str) -> String {
    let re = Regex::new(
        r"\b((?:float|int|vec[234]|ivec[234]|mat[234])\s+\w+\s*\[\s*(\w+)\s*\]\s*=\s*)\{([^{}]*)\}\s*;",
    )
    .unwrap();
    re.replace_all(src, |c: &regex::Captures| {
        let ty = c[1].split_whitespace().next().unwrap_or("float");
        let items = c[3].trim().trim_end_matches(',');
        format!("{}{}[{}]({});", &c[1], ty, &c[2], items)
    })
    .into_owned()
}

fn rename_hlsl_types(src: &str) -> String {
    let re = Regex::new(r"\bfloat([234])(x[234])?\b").unwrap();
    re.replace_all(src, |c: &regex::Captures| match c.get(2) {
        Some(m) if m.as_str()[1..] == c[1] => format!("mat{}", &c[1]),
        Some(m) => format!("mat{}{}", &c[1], m.as_str()),
        None => format!("vec{}", &c[1]),
    })
    .into_owned()
}

/// A global `const` initialised from a uniform (`const float t = pow(u_a, u_b);`)
/// is legal in WE's HLSL path but not in GLSL ES, where global initialisers must
/// be constant expressions (2800904666's bloom failed to compile). Turn each
/// such declaration into a macro so every use reads the live uniform.
fn demote_uniform_global_consts(src: &str) -> String {
    let re_uni = Regex::new(r"\buniform\s+\w+\s+(\w+)").unwrap();
    let mut uniforms: std::collections::HashSet<String> =
        re_uni.captures_iter(src).map(|c| c[1].to_string()).collect();
    for n in ["iResolution", "iTime", "iTimeDelta", "iFrame", "iMouse", "iDate", "g_Time"] {
        uniforms.insert(n.to_string());
    }
    let re_const = Regex::new(r"^\s*const\s+\w+\s+(\w+)\s*=\s*([^;]+);\s*$").unwrap();
    let re_ident = Regex::new(r"\b[A-Za-z_]\w*\b").unwrap();
    let mut depth: i32 = 0;
    let mut out = Vec::new();
    for line in src.lines() {
        let mut replaced = None;
        if depth == 0 {
            if let Some(c) = re_const.captures(line) {
                // WE's own uniforms (u_*, g_*) are often declared by the
                // harness rather than in this source (2800904666's u_gamma).
                if re_ident.find_iter(&c[2]).any(|m| {
                    let n = m.as_str();
                    uniforms.contains(n) || n.starts_with("u_") || n.starts_with("g_")
                }) {
                    replaced = Some(format!("#define {} ({})", &c[1], c[2].trim()));
                }
            }
        }
        let code = line.split("//").next().unwrap_or("");
        depth += code.matches('{').count() as i32 - code.matches('}').count() as i32;
        out.push(replaced.unwrap_or_else(|| line.to_string()));
    }
    let mut s = out.join("\n");
    if src.ends_with('\n') {
        s.push('\n');
    }
    s
}

/// Remove the `const` qualifier from function return types. Matches only when a
/// `(` follows the name (a function definition), so constant declarations like
/// `const float PI = 3.14;` are left untouched.
fn strip_const_function_returns(src: &str) -> String {
    let re = Regex::new(
        r"(?m)^(\s*)const\s+((?:void|float|vec[234]|mat[234]|int|uint|bool|ivec[234]|uvec[234]|bvec[234])\s+\w+\s*\()"
    ).unwrap();
    re.replace_all(src, "${1}${2}").into_owned()
}

/// GLSL ES 3.00 built-in functions that a WE shader must not redefine. Used to
/// drop user redefinitions (e.g. `float fract(float x){...}`) that would be a
/// "cannot be redeclared" compile error. `saturate` is intentionally absent — it
/// is NOT a GLSL built-in and is supplied by our preamble.
fn is_glsl_builtin_fn(name: &str) -> bool {
    matches!(
        name,
        "radians"
            | "degrees"
            | "sin"
            | "cos"
            | "tan"
            | "asin"
            | "acos"
            | "atan"
            | "sinh"
            | "cosh"
            | "tanh"
            | "asinh"
            | "acosh"
            | "atanh"
            | "pow"
            | "exp"
            | "log"
            | "exp2"
            | "log2"
            | "sqrt"
            | "inversesqrt"
            | "abs"
            | "sign"
            | "floor"
            | "trunc"
            | "round"
            | "roundEven"
            | "ceil"
            | "fract"
            | "mod"
            | "modf"
            | "min"
            | "max"
            | "clamp"
            | "mix"
            | "step"
            | "smoothstep"
            | "isnan"
            | "isinf"
            | "floatBitsToInt"
            | "floatBitsToUint"
            | "intBitsToFloat"
            | "uintBitsToFloat"
            | "length"
            | "distance"
            | "dot"
            | "cross"
            | "normalize"
            | "faceforward"
            | "reflect"
            | "refract"
            | "matrixCompMult"
            | "outerProduct"
            | "transpose"
            | "determinant"
            | "inverse"
            | "dFdx"
            | "dFdy"
            | "fwidth"
            | "texture"
            | "textureLod"
            | "textureProj"
            | "textureGrad"
            | "texelFetch"
    )
}

/// True for a scalar numeric literal expression (incl. a unary +/- of one).
fn is_scalar_literal_expr(e: &Expr) -> bool {
    match e {
        Expr::IntConst(_) | Expr::UIntConst(_) | Expr::FloatConst(_) | Expr::DoubleConst(_) => true,
        Expr::Unary(_, inner) => is_scalar_literal_expr(inner),
        _ => false,
    }
}

fn is_float_returning_builtin(name: &str) -> bool {
    matches!(
        name,
        "mix"
            | "clamp"
            | "smoothstep"
            | "step"
            | "pow"
            | "mod"
            | "min"
            | "max"
            | "dot"
            | "cross"
            | "reflect"
            | "refract"
            | "abs"
            | "sign"
            | "floor"
            | "ceil"
            | "fract"
            | "sqrt"
            | "inversesqrt"
            | "exp"
            | "exp2"
            | "log"
            | "log2"
            | "sin"
            | "cos"
            | "tan"
            | "asin"
            | "acos"
            | "atan"
            | "vec2"
            | "vec3"
            | "vec4"
            | "mat2"
            | "mat3"
            | "mat4"
    )
}

fn fix_compound_for_conditions(src: &str) -> String {
    let re = Regex::new(
        r"for\s*\(\s*([^;]+?)\s*;\s*([^;{}]+?)\s*&&\s*([^;{}]+?)\s*;\s*([^)]+?)\s*\)\s*\{",
    )
    .unwrap();

    re.replace_all(src, |caps: &regex::Captures| {
        let init = caps[1].trim();
        let lhs = caps[2].trim();
        let rhs = caps[3].trim();
        let incr = caps[4].trim();

        let bound_re = Regex::new(r"^\w+\s*[<>]=?\s*[\w.]+$").unwrap();
        let (bound, body_cond) = if bound_re.is_match(rhs) {
            (rhs, lhs)
        } else {
            (lhs, rhs)
        };

        format!("for ({init}; {bound}; {incr}) {{\nif (!({body_cond})) break;")
    })
    .into_owned()
}

/// Build a dedup key from a function signature line: `name(type,type,...)`.
///
/// Parameter names, qualifiers (`const`/`in`/`out`/`inout`) and precision
/// qualifiers are stripped so two declarations of the same overload match,
/// while distinct overloads (differing parameter types) produce distinct keys.
/// Falls back to just the name when the parameter list isn't on this line.
fn fn_signature_key(line: &str, name: &str) -> String {
    let after = match line.find('(') {
        Some(i) => &line[i + 1..],
        None => return name.to_string(),
    };
    // Capture up to the matching close paren on this line.
    let mut depth = 1i32;
    let mut params = String::new();
    let mut closed = false;
    for c in after.chars() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    closed = true;
                    break;
                }
            }
            _ => {}
        }
        params.push(c);
    }
    if !closed {
        // Multi-line signature — degrade to name-only (rare for WE helpers).
        return name.to_string();
    }
    let p = params.trim();
    let types: Vec<String> = if p.is_empty() || p == "void" {
        Vec::new()
    } else {
        p.split(',')
            .map(|param| {
                let toks: Vec<&str> = param
                    .split_whitespace()
                    .filter(|w| {
                        !matches!(
                            *w,
                            "const" | "in" | "out" | "inout" | "highp" | "mediump" | "lowp"
                        )
                    })
                    .collect();
                // Drop the trailing parameter name when present (>=2 tokens).
                if toks.len() >= 2 {
                    toks[..toks.len() - 1].join(" ")
                } else {
                    toks.join(" ")
                }
            })
            .collect()
    };
    format!("{}({})", name, types.join(","))
}

/// Remove duplicate GLSL function definitions.
///
/// After `#include` expansion and preprocessor evaluation, the same helper
/// function can appear multiple times when two different included files both
/// define it (e.g. `blurl3a`).  This pass keeps the first definition and
/// drops subsequent ones using brace-counting.
fn deduplicate_glsl_functions(src: &str) -> String {
    // Match lines that start a GLSL function definition: `type name(`.
    // Intentionally conservative — only matches known GLSL primitive return types
    // to avoid false-positives on variable declarations or function calls.
    let re_fn_def = Regex::new(
        r"^(?:void|float|double|vec[234]|dvec[234]|mat[234]|dmat[234]|int|uint|bool|ivec[234]|uvec[234]|bvec[234])\s+(\w+)\s*\("
    ).unwrap();

    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut out: Vec<&str> = Vec::new();
    let mut skip_depth: i32 = 0;
    let mut skip_await_brace = false;

    for line in src.lines() {
        let t = line.trim();

        if skip_depth > 0 || skip_await_brace {
            if skip_await_brace {
                if t.contains('{') {
                    skip_await_brace = false;
                    skip_depth = t.chars().filter(|&c| c == '{').count() as i32
                        - t.chars().filter(|&c| c == '}').count() as i32;
                    if skip_depth <= 0 {
                        skip_depth = 0;
                    }
                }
            } else {
                for c in t.chars() {
                    match c {
                        '{' => skip_depth += 1,
                        '}' => skip_depth -= 1,
                        _ => {}
                    }
                }
                if skip_depth <= 0 {
                    skip_depth = 0;
                }
            }
            continue;
        }

        if let Some(caps) = re_fn_def.captures(t) {
            // Key on the full signature (name + parameter types), not just the
            // name, so legitimate overloads (e.g. saturate(float)/saturate(vec3))
            // are all kept. Only genuine re-definitions (identical signature, e.g.
            // a helper included from two files) are dropped.
            let bare_name = caps[1].to_string();
            let fn_name = fn_signature_key(t, &bare_name);
            // Only treat as a definition if it's not a prototype (no trailing `;`)
            // and either has an opening brace or ends the signature with `)`.
            let is_def =
                !t.trim_end().ends_with(';') && (t.contains('{') || t.trim_end().ends_with(')'));
            if is_def {
                // Drop user redefinitions of GLSL ES built-in functions (e.g. a WE
                // shader defining its own `fract`/`mod`): redeclaring a built-in is
                // a compile error, and the built-in is semantically equivalent.
                if is_glsl_builtin_fn(&bare_name) || seen.contains(&fn_name) {
                    if t.contains('{') {
                        skip_depth = t.chars().filter(|&c| c == '{').count() as i32
                            - t.chars().filter(|&c| c == '}').count() as i32;
                        if skip_depth <= 0 {
                            skip_depth = 0;
                        }
                    } else {
                        skip_await_brace = true;
                    }
                    continue;
                }
                seen.insert(fn_name);
            }
        }

        out.push(line);
    }

    out.join("\n")
}

/// Collect declared `int` variable names from the body, then wrap each in
/// `float(...)` when it appears adjacent to any arithmetic operator.
///
/// Handles `int n = 8; ... someVec4 * n` → `someVec4 * float(n)` and
/// `1.0 / n` → `1.0 / float(n)`.
fn fix_int_variable_casts(body: &str) -> String {
    // Collect names declared as `int <name>` or `const int <name>`.
    let re_int_decl = Regex::new(r"\bconst\s+int\s+(\w+)\b|\bint\s+(\w+)\b").unwrap();
    let int_vars: std::collections::HashSet<String> = re_int_decl
        .captures_iter(body)
        .filter_map(|c| c.get(1).or_else(|| c.get(2)))
        .map(|m| m.as_str().to_string())
        .collect();

    if int_vars.is_empty() {
        return body.to_string();
    }

    let mut lines_out: Vec<String> = Vec::with_capacity(body.lines().count());
    for line in body.lines() {
        let t = line.trim();
        // Skip declaration lines and loop headers — int is correct there.
        if t.starts_with("int ")
            || t.starts_with("const int ")
            || t.contains("for (int ")
            || t.contains("for(int ")
        {
            lines_out.push(line.to_string());
            continue;
        }

        let mut s = line.to_string();
        for var in &int_vars {
            if !s.contains(var.as_str()) {
                continue;
            }
            // OP intvar → OP float(intvar)
            if let Ok(re) = Regex::new(&format!(r"([+\-*/]\s*)\b{}\b", regex::escape(var))) {
                s = re
                    .replace_all(&s, format!("${{1}}float({var})"))
                    .into_owned();
            }
            // intvar OP → float(intvar) OP. The `(^|[^.\w])` guard stops this
            // from matching a `.x` swizzle component (`hsl.x + 1`): `.` is a word
            // boundary, so `\bx\b` alone would turn `hsl.x` into `hsl.float(x)`
            // whenever an unrelated `int x` exists in the shader.
            // The trailing `([^=]|$)` keeps compound-assignment targets out:
            // `barLeft *= x` became `float(barLeft) *= x`, which is not an
            // l-value (2911866381's audio bars failed to compile).
            if let Ok(re) = Regex::new(&format!(r"(^|[^.\w]){}\b(\s*[+\-*/])([^=]|$)", regex::escape(var))) {
                s = re
                    .replace_all(&s, |caps: &regex::Captures| {
                        format!("{}float({var}){}{}", &caps[1], &caps[2], &caps[3])
                    })
                    .into_owned();
            }
            // Undo incorrect wrapping of ++ and -- (Rust regex has no lookahead/lookbehind,
            // so we fix up the cases that were wrongly wrapped above).
            s = s.replace(&format!("++float({var})"), &format!("++{var}"));
            s = s.replace(&format!("--float({var})"), &format!("--{var}"));
            s = s.replace(&format!("float({var})++"), &format!("{var}++"));
            s = s.replace(&format!("float({var})--"), &format!("{var}--"));
        }
        // Fix any double-wrapping from the two passes above: float(float(x)) → float(x)
        let re_double = Regex::new(r"float\(float\((\w+)\)\)").unwrap();
        s = re_double.replace_all(&s, "float($1)").into_owned();
        lines_out.push(s);
    }
    lines_out.join("\n")
}

/// Encode a small index as a digit-free lowercase-letter string (0→"a", 26→"ba").
/// Used to build unique placeholders that the int→float regexes won't match.
fn idx_to_letters(mut idx: usize) -> String {
    let mut s = Vec::new();
    loop {
        s.push(b'a' + (idx % 26) as u8);
        idx /= 26;
        if idx == 0 {
            break;
        }
        idx -= 1;
    }
    s.reverse();
    String::from_utf8(s).unwrap()
}

pub(super) fn fix_int_float_arithmetic(body: &str) -> String {
    // Literal integer immediately before an arithmetic operator (covers `2 * x`, `1 / y`)
    let re_before_op = Regex::new(r"(^|[^.\d\w])(\d+)(\s*[*/\-+])").unwrap();
    // Literal integer immediately after an arithmetic operator (covers `x * 2`, `x + 3`, etc.)
    // NOTE: `,` is deliberately excluded — comma-separated literals are function
    // arguments or constructor components, where int literals are either required
    // (an `int` parameter like `texSample(int x, int y, …)`) or already valid
    // (GLSL constructors auto-convert int → float). Float-converting them turned
    // `texSample(0, 0, …)` into `texSample(0, 0.0, …)` and broke the overload.
    // Unary `+`/`-` signs are handled in the replace closure below, not the regex.
    // A literal followed by a letter is suffixed (`1u`) and left alone.
    let re_after_op = Regex::new(r"([*/+\-]\s*)(\d+)([^.\dA-Za-z_])").unwrap();
    // float/vec variable initialized from an integer literal (`float x = 1;`)
    let re_float_init =
        Regex::new(r"((?:float|vec2|vec3|vec4|mat2|mat3|mat4)\s+\w+\s*=\s*)(\d+)(\s*;)").unwrap();
    // return of integer literal in a float-returning context (`return 1;` → `return 1.0;`)
    let re_return_int = Regex::new(r"(\breturn\s+)(\d+)(\s*;)").unwrap();
    // Swizzle component assignment: `.z = 0;` or `.w = 1;`
    // WE vertex shaders commonly assign integer literals to float vec components.
    let re_swizzle_assign = Regex::new(r"(\.[xyzwrgba]+\s*=\s*)(\d+)(\s*;)").unwrap();
    // Scientific-notation literals (e.g. `1.0e-10`, `5e+3`, `.5e9`). These must be
    // shielded from the int→float passes above — otherwise the exponent's digits
    // get a stray `.0` appended (`1.0e-10` → `1.0e-10.0`), which is a syntax error.
    let re_sci = Regex::new(r"(?:\d+\.?\d*|\.\d+)[eE][+-]?\d+").unwrap();

    let re_float_lit = Regex::new(r"\d\.\d").unwrap();
    let re_int_over_uniform = Regex::new(r"(^|[^.\w])(\d+)(\s*/\s*[ug]_)").unwrap();
    // An int literal divided by a WE math constant (`M_PI_2` and friends are
    // all float): `#define M_D_PI_2 1 / M_PI_2` (3351163962).
    let re_int_over_math_const = Regex::new(r"(^|[^.\w])(\d+)(\s*/\s*M_[A-Z0-9_]+\b)").unwrap();
    let mut out = String::with_capacity(body.len() + 64);
    for line in body.lines() {
        let t = line.trim();
        // A `uint`/`uvec` declaration is integer arithmetic: float-converting its
        // literals (`uint b = (a+1)%N` → `a+1.0`) cannot compile. The AST pass
        // gives those literals the `u` suffix instead.
        let uint_decl = t.starts_with("uint ") || t.starts_with("uvec");
        let processed = if t.starts_with("#define ") && re_int_over_math_const.is_match(t) {
            re_int_over_math_const
                .replace_all(line, "${1}${2}.0${3}")
                .into_owned()
        } else if t.starts_with("#define ") && re_float_lit.is_match(t) {
            // A macro body in float arithmetic dividing an int literal by a
            // material uniform: `pow(380 / u_wavelengths.r, 4.0)` (3011126896).
            re_int_over_uniform.replace_all(line, "${1}${2}.0${3}").into_owned()
        } else if t.is_empty() || t.starts_with("//") || t.starts_with('#') || uint_decl {
            line.to_string()
        } else {
            // Replace each sci-notation literal with a digit-free placeholder so
            // the regexes below can't touch its exponent, then restore afterwards.
            let mut sci: Vec<String> = Vec::new();
            let protected = re_sci
                .replace_all(line, |c: &regex::Captures| {
                    let ph = format!("\u{1}S{}\u{1}", idx_to_letters(sci.len()));
                    sci.push(c[0].to_string());
                    ph
                })
                .into_owned();
            let s = re_before_op
                .replace_all(&protected, "${1}${2}.0${3}")
                .into_owned();
            let s = re_after_op
                .replace_all(&s, |caps: &regex::Captures| {
                    let op = &caps[1];
                    // A unary `+`/`-` is a sign, not an operator: `texSample(-1, …)`
                    // must keep the int `-1` for its `int` parameter. Look back past
                    // whitespace to the real context char — a sign follows an
                    // operator/paren/comma/`=`, not an operand (word, `)`, `]`).
                    let is_sign = (op.starts_with('-') || op.starts_with('+')) && {
                        let start = caps.get(0).unwrap().start();
                        match s[..start].chars().rev().find(|c| !c.is_whitespace()) {
                            Some(c) => !(c.is_alphanumeric() || c == '_' || c == ')' || c == ']'),
                            None => true,
                        }
                    };
                    if is_sign {
                        caps[0].to_string()
                    } else {
                        format!("{}{}.0{}", &caps[1], &caps[2], &caps[3])
                    }
                })
                .into_owned();
            let s = re_float_init.replace_all(&s, "${1}${2}.0${3}").into_owned();
            let s = re_return_int.replace_all(&s, "${1}${2}.0${3}").into_owned();
            let mut s = re_swizzle_assign
                .replace_all(&s, "${1}${2}.0${3}")
                .into_owned();
            for (i, lit) in sci.iter().enumerate() {
                s = s.replace(&format!("\u{1}S{}\u{1}", idx_to_letters(i)), lit);
            }
            s
        };
        out.push_str(&processed);
        out.push('\n');
    }
    if !body.ends_with('\n') && out.ends_with('\n') {
        out.pop();
    }
    out
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sampler_remap() {
        let src = "vec4 c = texture2D(g_Texture0, uv) + texture2D(g_Texture1, uv);";
        let (out, _, _) = convert_we_glsl(src);
        assert!(out.contains("iChannel0"), "iChannel0 not found: {}", out);
        assert!(out.contains("iChannel1"), "iChannel1 not found: {}", out);
        // (The preamble aliases g_Texture4-7Resolution; samplers must be gone.)
        assert!(!out.contains("(g_Texture0") && !out.contains("(g_Texture1"), "g_Texture not removed: {}", out);
    }

    #[test]
    fn test_time_and_res_remap() {
        let src = "float t = g_Time; vec2 r = g_Resolution;";
        let (out, _, _) = convert_we_glsl(src);
        assert!(out.contains("iTime"), "{}", out);
        assert!(out.contains("iResolution"), "{}", out);
    }

    #[test]
    fn test_texcoord_remap() {
        let src = "vec4 c = texSample2D(g_Texture0, v_TexCoord.xy);";
        let (out, _, _) = convert_we_glsl(src);
        assert!(out.contains("vUv"), "{}", out);
        assert!(!out.contains("v_TexCoord.xy"), "{}", out);
        assert!(out.contains("texture2D(iChannel0"), "{}", out);
    }

    #[test]
    fn test_texcoord_bare_remap() {
        // WE's v_TexCoord varying is vec2, so bare usage should map to vUv (vec2)
        let src = "vec2 tc = v_TexCoord;";
        let (out, _, _) = convert_we_glsl(src);
        assert!(out.contains("vUv"), "{}", out);
        assert!(!out.contains("v_TexCoord;"), "{}", out);
    }

    #[test]
    fn test_gaussian_blur_direction_horizontal() {
        // WE Gaussian blur shader — horizontal pass (no VERTICAL combo)
        // v_TexCoord.zw carries blur direction from vertex shader; must become vec2(1/W, 0)
        let src = "// [COMBO] {\"material\":\"g_Vertical\",\"combo\":\"VERTICAL\",\"type\":\"options\",\"default\":0}\nvoid main() { gl_FragColor = blur13a(v_TexCoord.xy, v_TexCoord.zw); }";
        let ctx = WeGlslContext {
            combo_overrides: [("VERTICAL".to_string(), 0i64)].into(),
            ..Default::default()
        };
        let (out, _, _) = convert_we_glsl_ctx(src, &ctx);
        assert!(
            out.contains("vec2(1.0/g_Texture0Resolution.x, 0.0)"),
            "horizontal blur direction wrong:\n{}",
            &out[out.len().saturating_sub(200)..]
        );
        assert!(
            !out.contains("blur13a(vUv, vUv)"),
            "blur still has vUv direction:\n{}",
            &out[out.len().saturating_sub(200)..]
        );
    }

    #[test]
    fn test_gaussian_blur_direction_vertical() {
        // WE Gaussian blur shader — vertical pass (VERTICAL=1 combo)
        // v_TexCoord.zw carries blur direction; must become vec2(0, 1/H)
        let src = "// [COMBO] {\"material\":\"g_Vertical\",\"combo\":\"VERTICAL\",\"type\":\"options\",\"default\":0}\nvoid main() { gl_FragColor = blur13a(v_TexCoord.xy, v_TexCoord.zw); }";
        let ctx = WeGlslContext {
            combo_overrides: [("VERTICAL".to_string(), 1i64)].into(),
            ..Default::default()
        };
        let (out, _, _) = convert_we_glsl_ctx(src, &ctx);
        assert!(
            out.contains("vec2(0.0, 1.0/g_Texture0Resolution.y)"),
            "vertical blur direction wrong:\n{}",
            &out[out.len().saturating_sub(200)..]
        );
        assert!(
            !out.contains("blur13a(vUv, vUv)"),
            "blur still has vUv direction:\n{}",
            &out[out.len().saturating_sub(200)..]
        );
    }

    #[test]
    fn test_texcoord_clouds_not_remapped() {
        let src = "vec4 c = texture2D(iChannel1, v_TexCoordClouds.xy);";
        let (out, _, issues) = convert_we_glsl(src);
        assert!(out.contains("v_TexCoordClouds"), "{}", out);
        assert!(
            !issues.iter().any(|i| i.contains("v_TexCoordClouds")),
            "{:?}",
            issues
        );
    }

    #[test]
    fn test_uniform_decl_removed() {
        let src = "uniform sampler2D g_Texture0; // main\nuniform float g_Time;";
        let (out, _, _) = convert_we_glsl(src);
        assert!(!out.contains("uniform sampler2D g_Texture0"), "{}", out);
        assert!(!out.contains("uniform float g_Time"), "{}", out);
    }

    #[test]
    fn test_varying_decl_removed() {
        let src = "varying vec4 v_TexCoord;\nvarying vec2 v_TexCoordClouds;";
        let (out, _, _) = convert_we_glsl(src);
        assert!(
            !out.lines().any(|l| l.trim_start().starts_with("varying ")),
            "{}",
            out
        );
    }

    #[test]
    fn test_material_uniform_slider_extracted() {
        let src = r#"uniform float g_Strength; // {"material":"strength","label":"Strength","default":0.5,"range":[0.0,2.0]}
float x = g_Strength;"#;
        let (out, props, issues) = convert_we_glsl(src);
        assert!(!out.contains("uniform float g_Strength"), "{}", out);
        assert!(out.contains("g_Strength"), "{}", out);
        assert!(props.contains_key("g_Strength"), "{:?}", props);
        if let Some(PropertyDef::Slider {
            default,
            min,
            max,
            uniform,
            ..
        }) = props.get("g_Strength")
        {
            assert!((default - 0.5).abs() < 1e-9);
            assert!((min - 0.0).abs() < 1e-9);
            assert!((max - 2.0).abs() < 1e-9);
            assert_eq!(uniform.as_deref(), Some("g_Strength"));
        } else {
            panic!(
                "Expected Slider property, got {:?}",
                props.get("g_Strength")
            );
        }
        assert!(
            !issues.iter().any(|i| i.contains("g_Strength")),
            "{:?}",
            issues
        );
    }

    #[test]
    fn test_material_uniform_without_g_prefix_extracted() {
        // Workshop shaders name material constants freely (u_Scale); left as a
        // bare uniform it reads 0 and `x / u_Scale` blacks out the layer.
        let src = r#"uniform float u_Scale; // {"material":"Scale","default":2,"range":[-10,10]}
float x = 1.0 / u_Scale;"#;
        let (out, props, _) = convert_we_glsl(src);
        assert!(!out.contains("uniform float u_Scale;"), "{}", out);
        assert!(props.contains_key("u_Scale"), "{:?}", props);
    }

    #[test]
    fn test_property_uniform_types_reach_type_fix() {
        // WE truncates vec2 → float implicitly; the type-fix pass needs to know
        // `u_speed` (a harness-declared property) is a float to fix it.
        let src = r#"uniform float u_speed; // {"material":"speed","default":0.5}
void main() { float p = vUv.yx * u_speed; gl_FragColor = vec4(p); }"#;
        let (out, _, _) = convert_we_glsl(src);
        assert!(out.contains("u_speed).x"), "{}", out);
    }

    #[test]
    fn test_material_uniform_color_extracted() {
        let src = r##"uniform vec3 g_Color1; // {"material":"color","label":"Color","default":"1 0.5 0","type":"color"}"##;
        let (_, props, _) = convert_we_glsl(src);
        assert!(props.contains_key("g_Color1"), "{:?}", props);
        if let Some(PropertyDef::Color {
            default, uniform, ..
        }) = props.get("g_Color1")
        {
            assert_eq!(default, "#ff8000");
            assert_eq!(uniform.as_deref(), Some("g_Color1"));
        } else {
            panic!("Expected Color property, got {:?}", props.get("g_Color1"));
        }
    }

    #[test]
    fn test_material_uniform_toggle_extracted() {
        let src =
            r#"uniform bool g_Enable; // {"material":"enable","label":"Enable","default":true}"#;
        let (_, props, _) = convert_we_glsl(src);
        assert!(props.contains_key("g_Enable"), "{:?}", props);
        if let Some(PropertyDef::Toggle { default, .. }) = props.get("g_Enable") {
            assert!(*default);
        } else {
            panic!("Expected Toggle property, got {:?}", props.get("g_Enable"));
        }
    }

    #[test]
    fn lut_flip_y_is_inverted_for_bottom_up_textures() {
        let mut c = HashMap::from([("LUT_FLIP_Y".to_string(), 0)]);
        invert_lut_flip_y(&mut c);
        assert_eq!(c["LUT_FLIP_Y"], 1);
        invert_lut_flip_y(&mut c);
        assert_eq!(c["LUT_FLIP_Y"], 0);
    }

    #[test]
    fn test_combo_evaluation_if_taken() {
        let src = "// [COMBO] {\"combo\":\"PERSPECTIVE\",\"default\":1}\n\
                   #if PERSPECTIVE == 1\nfloat taken = 1.0;\n#else\nfloat taken = 0.0;\n#endif";
        let (out, _, _) = convert_we_glsl(src);
        assert!(
            out.contains("taken = 1.0"),
            "expected taken branch: {}",
            out
        );
        assert!(
            !out.contains("taken = 0.0"),
            "unexpected else branch: {}",
            out
        );
    }

    #[test]
    fn paired_vertex_default_and_scene_override_select_fragment_branch() {
        let mut ctx = WeGlslContext { vertex_src: Some("// [COMBO] {\"combo\":\"EDGES\",\"default\":4}".into()), ..Default::default() };
        let src = "#if EDGES == 4\nfloat rays = 4.0;\n#else\nfloat rays = 2.0;\n#endif";
        assert!(convert_we_glsl_ctx(src, &ctx).0.contains("rays = 4.0"));
        ctx.combo_overrides.insert("EDGES".into(), 2);
        assert!(convert_we_glsl_ctx(src, &ctx).0.contains("rays = 2.0"));
    }

    #[test]
    fn test_combo_evaluation_else_taken() {
        let src = "// [COMBO] {\"combo\":\"SHADING\",\"default\":7}\n\
                   #if SHADING == 100\nfloat shading = special;\n#else\nfloat shading = normal;\n#endif";
        let (out, _, _) = convert_we_glsl(src);
        assert!(out.contains("normal"), "expected else branch: {}", out);
        assert!(!out.contains("special"), "unexpected if branch: {}", out);
    }

    #[test]
    fn test_include_removed() {
        let src = "#include \"common.h\"\nvoid main() {}";
        let (out, _, _) = convert_we_glsl(src);
        assert!(!out.contains("#include"), "{}", out);
        assert!(out.contains("void main()"), "{}", out);
    }

    #[test]
    fn test_cast_macros() {
        let src = "vec4 v = CAST4(1.0); vec3 c = CAST3(0.5);";
        let (out, _, _) = convert_we_glsl(src);
        assert!(out.contains("vec4(1.0)"), "{}", out);
        assert!(out.contains("vec3(0.5)"), "{}", out);
    }

    #[test]
    fn test_word_boundary_no_false_positive() {
        let src = "float x = g_Timestamp;";
        let (out, _, _) = convert_we_glsl(src);
        assert!(out.contains("g_Timestamp"), "{}", out);
    }

    #[test]
    fn test_we_rgb_to_hex() {
        assert_eq!(we_rgb_to_hex("1 1 1"), Some("#ffffff".to_string()));
        assert_eq!(we_rgb_to_hex("0 0 0"), Some("#000000".to_string()));
        assert_eq!(we_rgb_to_hex("1 0.5 0"), Some("#ff8000".to_string()));
        assert_eq!(we_rgb_to_hex("bad"), None);
    }

    #[test]
    fn test_int_before_multiply() {
        let result = fix_int_float_arithmetic("float b = 2 * abs(x - 0.5);");
        assert!(result.contains("2.0 *"), "expected 2.0 *: {}", result);
        assert!(
            !result.contains("= 2 "),
            "raw int literal should be gone: {}",
            result
        );
    }

    #[test]
    fn test_int_after_multiply() {
        let result = fix_int_float_arithmetic("float s = x * 2;");
        assert!(result.contains("* 2.0"), "expected * 2.0: {}", result);
    }

    #[test]
    fn test_float_init_int() {
        let result = fix_int_float_arithmetic("float mask = 1;");
        assert!(result.contains("= 1.0;"), "expected = 1.0;: {}", result);
        assert!(
            !result.contains("= 1;"),
            "raw int should be gone: {}",
            result
        );
    }

    #[test]
    fn test_already_float_untouched() {
        let result = fix_int_float_arithmetic("float x = 1.0;");
        assert!(result.contains("= 1.0;"), "{}", result);
        assert!(
            !result.contains("1.0.0"),
            "must not double-suffix: {}",
            result
        );
    }

    #[test]
    fn test_vec_identifier_digit_untouched() {
        let result = fix_int_float_arithmetic("vec2 uv = vec2(0.5, 0.5);");
        assert!(result.contains("vec2"), "{}", result);
        assert!(
            !result.contains("vec2.0"),
            "vec2 must not become vec2.0: {}",
            result
        );
    }

    #[test]
    fn test_int_function_args_not_float_converted() {
        // `texSample(int, int, vec2)` must keep its int arguments intact —
        // converting them to float breaks the overload resolution. This covers
        // both positive and negative (unary-minus) literals.
        let src = "vec3 texSample(int x, int y, vec2 fragCoord) { return vec3(0.0); }\nvec3 c = texSample(-1, -1, vUv) + texSample(0, 0, vUv);";
        let result = fix_int_float_arithmetic(src);
        assert!(
            result.contains("texSample(-1, -1, vUv)"),
            "negative int args must stay int: {}",
            result
        );
        assert!(
            result.contains("texSample(0, 0, vUv)"),
            "int args must stay int: {}",
            result
        );
        assert!(!result.contains("-1.0") && !result.contains("0.0,"), "{}", result);
        // Binary arithmetic must still convert: `x - 1` → `x - 1.0`.
        let arith = fix_int_float_arithmetic("float y = x - 1;");
        assert!(arith.contains("- 1.0"), "binary minus must convert: {}", arith);
    }

    #[test]
    fn test_uint_literals_not_float_converted() {
        let decl = fix_int_float_arithmetic("uint b = (a + 1u) % 64u;");
        assert_eq!(decl, "uint b = (a + 1u) % 64u;");
        // A suffixed literal elsewhere keeps its suffix.
        let idx = fix_int_float_arithmetic("float v = arr[i + 1u];");
        assert!(idx.contains("+ 1u]"), "{}", idx);
    }

    #[test]
    fn test_binary_minus_int() {
        let result = fix_int_float_arithmetic("vec3 n = v.xyz * 2.0 - 1;");
        assert!(result.contains("- 1.0"), "expected - 1.0: {}", result);
        assert!(
            !result.contains("- 1;"),
            "raw int should be gone: {}",
            result
        );
        // No-space case: the char right before `-` is the digit of `2.0`, which
        // must not stop the conversion (this was the silent-blank root cause).
        let tight = fix_int_float_arithmetic("vec3 n = g_P*2.0-1;");
        assert!(tight.contains("2.0-1.0"), "tight float-minus-int: {}", tight);
        assert!(fix_int_float_arithmetic("float x = f(v)-1;").contains(")-1.0"));
    }

    #[test]
    fn test_comment_lines_skipped() {
        let src = "// float x = 2 * y;";
        let result = fix_int_float_arithmetic(src);
        assert_eq!(result, src);
    }

    #[test]
    fn test_texture2d_lod_compat_macro_present() {
        let (out, _, _) =
            convert_we_glsl("void main() { gl_FragColor = texture2DLod(iChannel0, vUv, 0.0); }");
        assert!(
            out.contains("texture2DLod"),
            "compat macro mapping must appear: {}",
            out
        );
        assert!(
            out.contains("textureLod"),
            "textureLod target must appear: {}",
            out
        );
        assert!(
            !out.contains("GL_EXT_shader_texture_lod"),
            "old extension guard should be gone: {}",
            out
        );
    }

    #[test]
    fn test_int_float_via_convert_we_glsl() {
        let src = "void main() { float blend = 2 * abs(vUv.x - 0.5); float mask = 1; gl_FragColor = vec4(blend, mask, 0.0, 1.0); }";
        let (out, _, _) = convert_we_glsl(src);
        assert!(
            out.contains("2.0*") || out.contains("2.0 *"),
            "int before * must be fixed: {}",
            out
        );
        assert!(
            out.contains("mask = 1.0;"),
            "float init must be fixed: {}",
            out
        );
    }

    #[test]
    fn test_swizzle_on_digit_suffix_name_untouched() {
        let src = "void main() { vec2 uv = iChannel0.xy + iChannel1.zw; gl_FragColor = texture2D(iChannel0, uv); }";
        let (out, _, _) = convert_we_glsl(src);
        assert!(!out.contains(".0xy"), "swizzle .xy mangled: {}", out);
        assert!(!out.contains(".0zw"), "swizzle .zw mangled: {}", out);
        assert!(out.contains("iChannel0"), "{}", out);
    }

    #[test]
    fn test_material_uniform_string_encoded_default() {
        let src = r#"uniform float g_Speed; // {"material":"speed","label":"Speed","default":"0.75","range":[0,2]}"#;
        let (_, props, _) = convert_we_glsl(src);
        assert!(
            props.contains_key("g_Speed"),
            "property not extracted: {:?}",
            props
        );
        if let Some(PropertyDef::Slider { default, max, .. }) = props.get("g_Speed") {
            assert!((*default - 0.75).abs() < 1e-9, "default wrong: {}", default);
            assert!((*max - 2.0).abs() < 1e-9, "max wrong: {}", max);
        } else {
            panic!("Expected Slider, got {:?}", props.get("g_Speed"));
        }
    }

    #[test]
    fn test_vec3_non_color_in_range_treated_as_color() {
        let src = r##"uniform vec3 g_Tint; // {"material":"tint","label":"Tint","default":"0.5 0.5 1.0"}"##;
        let (out, props, _) = convert_we_glsl(src);
        assert!(
            props.contains_key("g_Tint"),
            "property not extracted: {:?}",
            props
        );
        assert!(matches!(
            props.get("g_Tint"),
            Some(PropertyDef::Color { .. })
        ));
        assert!(
            !out.contains("uniform vec3 g_Tint"),
            "declaration not removed: {}",
            out
        );
    }

    #[test]
    fn test_vec3_non_color_out_of_range_baked_as_const() {
        let src = r##"uniform vec3 g_Tiling; // {"material":"tiling","label":"Tiling","default":"2 3 0"}"##;
        let (out, props, _) = convert_we_glsl(src);
        assert!(
            !props.contains_key("g_Tiling"),
            "should not be a property: {:?}",
            props
        );
        assert!(
            !out.contains("uniform vec3 g_Tiling"),
            "uniform should be gone: {}",
            out
        );
        assert!(out.contains("g_Tiling"), "name must remain: {}", out);
        assert!(
            out.contains("2.0") || out.contains("2,"),
            "tiling x baked wrong: {}",
            out
        );
        assert!(
            out.contains("3.0") || out.contains("3,"),
            "tiling y baked wrong: {}",
            out
        );
    }

    #[test]
    fn baked_vectors_use_the_scene_value_and_include_vec2() {
        // The sparkles ("nitro") effect: with its bounds left at zero, every
        // pixel sparkled; the scene sets them, and a vertex vec4 too.
        let src = concat!(
            "uniform vec2 g_NitroRanges; // {\"default\":\"0.3 0.25\",\"material\":\"bounds\"}\n",
            "uniform vec2 g_NitroScales; // {\"default\":\"1 2\",\"material\":\"scale\"}\n",
            "uniform vec4 g_NitroSpeeds; // {\"default\":\"-0.1 0.7 0.1 -0.5\",\"material\":\"speed\"}\n",
            "void main() { gl_FragColor = vec4(g_NitroRanges, g_NitroScales) + g_NitroSpeeds; }\n",
        );
        let ctx = WeGlslContext {
            const_shader_values: [
                ("bounds".to_string(), serde_json::json!("0.60000 0.60000")),
                (
                    "speed".to_string(),
                    serde_json::json!({"value": "0.05 0 -0.05 0"}),
                ),
            ]
            .into(),
            ..Default::default()
        };
        let (out, props, _) = convert_we_glsl_ctx(src, &ctx);
        assert!(props.is_empty(), "{props:?}");
        assert!(
            out.contains("vec2 g_NitroRanges = vec2(0.6, 0.6);"),
            "{out}"
        );
        assert!(
            out.contains("vec2 g_NitroScales = vec2(1.0, 2.0);"),
            "default kept: {out}"
        );
        assert!(
            out.contains("vec4 g_NitroSpeeds = vec4(0.05, 0.0, -0.05, 0.0);"),
            "{out}"
        );
        assert!(!out.contains("uniform vec2"), "{out}");
    }

    #[test]
    fn test_ripple_uniforms_injected_when_v_texcoordripple_used() {
        let src =
            "void main() { vec4 c = texture2D(iChannel0, v_TexCoordRipple.xy); gl_FragColor = c; }";
        let (out, props, _) = convert_we_glsl(src);
        assert!(
            out.contains("_we_ripple_uv"),
            "ripple fn not injected: {}",
            &out[..200.min(out.len())]
        );
        for name in &[
            "g_AnimationSpeed",
            "g_Scale",
            "g_ScrollSpeed",
            "g_Direction",
            "g_Ratio",
        ] {
            assert!(
                props.contains_key(*name),
                "ripple uniform '{name}' not in extracted_props: {props:?}"
            );
            if let Some(PropertyDef::Slider { uniform, .. }) = props.get(*name) {
                assert_eq!(uniform.as_deref(), Some(*name));
            } else {
                panic!("{name} should be a Slider property");
            }
        }
    }

    #[test]
    fn ripple_displacement_is_flipped_to_y_up() {
        let src = "void main() { vec2 texCoord = v_TexCoord.xy; \
                   vec4 rippleCoords = v_TexCoordRipple; \
                   vec3 normal = normalize(texture2D(iChannel2, rippleCoords.xy).xyz); \
                   texCoord.xy += normal.xy * g_Strength * g_Strength; \
                   gl_FragColor = texture2D(iChannel0, texCoord); }";
        let (out, _, _) = convert_we_glsl(src);
        assert!(
            out.contains("texCoord.xy += vec2(normal.x, -normal.y)*"),
            "{out}"
        );
        assert!(!out.contains("+= normal.xy"), "{out}");
        // Other displacement shaders are left alone.
        let other = "void main() { vec2 texCoord = v_TexCoord.xy; vec3 normal = vec3(0.0); \
                     texCoord.xy += normal.xy * 0.1; gl_FragColor = texture2D(iChannel0, texCoord); }";
        let (out, _, _) = convert_we_glsl(other);
        assert!(!out.contains("-normal.y"), "{out}");
    }

    #[test]
    fn test_ripple_uniforms_const_shader_values_override() {
        let src = "void main() { gl_FragColor = texture2D(iChannel0, v_TexCoordRipple.xy); }";
        let ctx = WeGlslContext {
            const_shader_values: {
                let mut m = HashMap::new();
                m.insert("animationspeed".to_string(), serde_json::json!(2.5));
                m.insert("scale".to_string(), serde_json::json!(0.3));
                m
            },
            ..Default::default()
        };
        let (_, props, _) = convert_we_glsl_ctx(src, &ctx);

        if let Some(PropertyDef::Slider { default, .. }) = props.get("g_AnimationSpeed") {
            assert!(
                (*default - 2.5).abs() < 1e-9,
                "animationspeed override not applied"
            );
        } else {
            panic!("g_AnimationSpeed not found");
        }
        if let Some(PropertyDef::Slider { default, .. }) = props.get("g_Scale") {
            assert!((*default - 0.3).abs() < 1e-9, "scale override not applied");
        } else {
            panic!("g_Scale not found");
        }
    }

    #[test]
    fn test_bare_we_uniform_no_redefinition() {
        let src = r##"
uniform vec2 g_Scale;
void main() {
    vec2 p = vUv * g_Scale;
    gl_FragColor = texture2D(iChannel0, p);
}
"##;
        let (out, _, _) = convert_we_glsl(src);
        assert!(
            !out.contains("uniform vec2 g_Scale"),
            "bare uniform declaration should be removed:\n{out}"
        );
        let decl_count = out.matches("g_Scale =").count() + out.matches("g_Scale=").count();
        assert!(
            decl_count <= 1,
            "g_Scale declared {decl_count} times:\n{out}"
        );
    }

    #[test]
    fn test_compound_for_condition_rewritten() {
        let src = r#"
void main() {
    float numLayers = 24.0;
    float layerDepth = 1.0/numLayers;
    float currentLayerDepth = 1.0;
    float currentDepthMapValue = 0.5;
    for (float i = 0.0; currentLayerDepth>currentDepthMapValue&&i<numLayers; i++) {
        currentDepthMapValue += 0.1;
        currentLayerDepth -= layerDepth;
    }
    gl_FragColor = vec4(currentLayerDepth);
}
"#;
        let (out, _, _) = convert_we_glsl(src);
        assert!(
            !out.contains("currentLayerDepth>currentDepthMapValue&&i<numLayers"),
            "compound for condition should be rewritten:\n{out}"
        );
        assert!(
            out.contains("i<numLayers") || out.contains("i < numLayers"),
            "simple bound should remain:\n{out}"
        );
        assert!(out.contains("break"), "break should be inserted:\n{out}");
    }

    #[test]
    fn test_foliage_sway_v_params_amplitude_fixed() {
        let src = r#"
uniform sampler2D g_Texture0; // {"hidden":true}
uniform float g_Speed; // {"material":"speeduv","label":"Speed","default":3,"range":[0.01,20]}
varying vec4 v_Params;
void main() {
    float amp = v_Params.z; //g_Strength * 0.01;
    gl_FragColor = texSample2D(g_Texture0, vUv) * amp;
}
"#;
        let (out, _, _) = convert_we_glsl(src);
        assert!(
            out.contains("g_Strength * g_Strength * 0.03"),
            "v_Params.z should use boosted amplitude formula:\n{out}"
        );
        assert!(
            !out.contains("vec4(0.5, 0.5, 0.5, 0.5)"),
            "flat 0.5 stub should not be present when g_Strength is declared:\n{out}"
        );
    }

    #[test]
    fn mvp_vertex_positions_are_texture_pixels() {
        let frag = "varying vec2 v_Position;\nvoid main() { gl_FragColor = vec4(v_Position, 0.0, 1.0); }\n";
        let vertex = "uniform mat4 g_ModelViewProjectionMatrix;\nattribute vec3 a_Position;\nvarying vec2 v_Position;\nvoid main() { gl_Position = mul(vec4(a_Position, 1.0), g_ModelViewProjectionMatrix); v_Position.xy = a_Position.xy; }\n";
        let (out, _) = inline_vertex_varyings(frag, vertex, &HashMap::new()).expect("inlined");
        assert!(out.contains("vec3 a_Position = vec3((vUv * 2.0 - 1.0) * g_Texture0Resolution.xy * 0.5, 0.0);"), "{out}");
        assert!(out.contains("mat4(2.0 / g_Texture0Resolution.x"), "{out}");
        let clip = "attribute vec3 a_Position;\nvarying vec2 v_Position;\nvoid main() { gl_Position = vec4(a_Position, 1.0); v_Position.xy = a_Position.xy; }\n";
        let (out, _) = inline_vertex_varyings(frag, clip, &HashMap::new()).expect("inlined");
        assert!(out.contains("vec3 a_Position = vec3(vUv * 2.0 - 1.0, 0.0);"), "{out}");
    }

    #[test]
    fn solid_layer_effect_sees_its_own_size() {
        let frag = "varying vec2 v_Position;\nvoid main() { vec2 uv = 2.0 * v_Position / g_Texture0Resolution.y; gl_FragColor = vec4(uv, 0.0, 1.0); }\n";
        let vertex = "uniform mat4 g_ModelViewProjectionMatrix;\nattribute vec3 a_Position;\nvarying vec2 v_Position;\nvoid main() { gl_Position = mul(vec4(a_Position, 1.0), g_ModelViewProjectionMatrix); v_Position.xy = a_Position.xy; }\n";
        let (inlined, _) = inline_vertex_varyings(frag, vertex, &HashMap::new()).expect("inlined");
        let out = solid_layer_resolution(&inlined, [128.0, 128.0]);
        let vis = "vec2(min(128.0, 128.0 * g_Texture0Resolution.x / g_Texture0Resolution.y), min(128.0, 128.0 * g_Texture0Resolution.y / g_Texture0Resolution.x))";
        assert!(out.contains(&format!("vec3 a_Position = vec3((vUv * 2.0 - 1.0) * {vis} * 0.5, 0.0);")), "{out}");
        assert!(out.contains(&format!("mat4(2.0 / {vis}.x")), "{out}");
        assert!(out.contains("2.0 * _we_v_Position / vec2(128.0, 128.0).y"), "{out}");
        assert!(!out.replace(vis, "").contains("g_Texture0Resolution"), "{out}");
    }

    #[test]
    fn vertex_uniform_of_another_type_reads_a_converted_copy() {
        // 3516106265: `vec2 u_refResolution` in the vertex, `float` in the frag.
        let frag = "varying vec3 v_Transform;\nuniform float u_ref; // {\"material\":\"Ref\",\"default\":512}\nvoid main() { gl_FragColor = vec4(v_Transform, 1.0); }\n";
        let vertex = "uniform vec2 u_ref; // {\"material\":\"Ref\",\"default\":\"512 512\"}\nvarying vec3 v_Transform;\nvoid main() { v_Transform.x = u_ref.x; }\n";
        let (out, _) = inline_vertex_varyings(frag, vertex, &HashMap::new()).expect("inlined");
        assert!(out.contains("#define _we_vu_u_ref vec2(u_ref)"), "{out}");
        assert!(out.contains("= _we_vu_u_ref.x"), "{out}");
        let frag2 = frag.replace("void main() {", "void main() {\n#define res u_ref\n");
        let vertex2 = vertex.replace("void main()", "#define res u_ref\nvoid main()").replace("u_ref.x", "res.x");
        let (out, _) = inline_vertex_varyings(&frag2, &vertex2, &HashMap::new()).expect("inlined");
        assert!(out.contains("#undef res"), "{out}");
    }

    #[test]
    fn test_builtin_transform_uv_identity_preserves_we_formula() {
        let frag = r#"varying vec2 v_TexCoord;
uniform sampler2D g_Texture0; // {"material":"Framebuffer","hidden":true}
void main() { gl_FragColor = texSample2D(g_Texture0, v_TexCoord); }"#;
        let vertex = r#"// [COMBO] {"material":"Mode","combo":"MODE","type":"options","default":0}
uniform vec2 g_Offset; // {"material":"Offset","default":"0 0"}
uniform vec2 g_Scale; // {"material":"Scale","default":"1 1"}
uniform float g_Direction; // {"material":"Angle","default":0}
varying vec2 v_TexCoord;
vec2 applyFx(vec2 v) { return v; }
void main() { v_TexCoord = applyFx(v_TexCoord); }"#;
        let ctx = WeGlslContext {
            vertex_src: Some(vertex.to_string()),
            ..Default::default()
        };
        let (out, _, _) = convert_we_glsl_ctx(frag, &ctx);
        assert!(out.contains("vec2 _we_transform_uv(vec2 v)"), "{out}");
        assert!(out.contains("vec2(0.0, 0.0))*vec2(1.0, 1.0)"), "{out}");
        assert!(out.contains("texture2D(iChannel0, _we_transform_uv(vUv))"), "{out}");
    }

    #[test]
    fn transformed_texcoord_written_by_the_fragment_is_a_local() {
        let frag = "varying vec2 v_TexCoord;\nvoid main() {\n v_TexCoord.y = 1.0 - v_TexCoord.y;\n gl_FragColor = texture2D(iChannel0, v_TexCoord);\n}";
        let vertex = r#"// [COMBO] {"material":"Mode","combo":"MODE","type":"options","default":0}
uniform vec2 g_Offset; // {"material":"Offset","default":"0 0"}
uniform vec2 g_Scale; // {"material":"Scale","default":"1 1"}
uniform float g_Direction; // {"material":"Angle","default":0}
varying vec2 v_TexCoord;
vec2 applyFx(vec2 v) { return v; }
void main() { v_TexCoord = applyFx(v_TexCoord); }"#;
        let ctx = WeGlslContext { vertex_src: Some(vertex.to_string()), ..Default::default() };
        let (out, _, _) = convert_we_glsl_ctx(frag, &ctx);
        assert!(out.contains("vec2 _we_tc = _we_transform_uv(vUv);"), "{out}");
        assert!(!out.contains("_we_transform_uv(vUv).y ="), "{out}");
    }

    #[test]
    fn test_builtin_transform_uv_authored_scale_angle_offset() {
        let frag = "varying vec2 v_TexCoord;\nvoid main() { gl_FragColor = texture2D(iChannel0, v_TexCoord); }";
        let vertex = r#"// [COMBO] {"material":"Mode","combo":"MODE","type":"options","default":0}
uniform vec2 g_Offset; // {"material":"Offset","default":"0 0"}
uniform vec2 g_Scale; // {"material":"Scale","default":"1 1"}
uniform float g_Direction; // {"material":"Angle","default":0}
varying vec2 v_TexCoord;
vec2 applyFx(vec2 v) { return v; }
void main() { v_TexCoord = applyFx(v_TexCoord); }"#;
        let ctx = WeGlslContext {
            const_shader_values: [
                ("scale".to_string(), serde_json::json!("0.5 1")),
                ("angle".to_string(), serde_json::json!(0.25)),
                ("offset".to_string(), serde_json::json!("0.1 -0.2")),
            ]
            .into_iter()
            .collect(),
            vertex_src: Some(vertex.to_string()),
            ..Default::default()
        };
        let (out, _, _) = convert_we_glsl_ctx(frag, &ctx);
        assert!(out.contains("rotateVec2(v-vec2(0.5), 0.25)"), "{out}");
        assert!(out.contains("vec2(0.1, -0.2))*vec2(0.5, 1.0)"), "{out}");
        assert!(out.contains("texture2D(iChannel0, _we_transform_uv(vUv))"), "{out}");
    }

    #[test]
    fn test_foliage_sway_v_texcoordnoise_scaled() {
        let src = r#"
uniform sampler2D g_Texture0; // {"hidden":true}
uniform sampler2D g_Texture2; // {"label":"noise","default":"util/noise"}
varying vec4 v_TexCoordNoise;
varying vec4 v_Params;
void main() {
    float amp = v_Params.z; //g_Strength * 0.01;
    vec3 noise = texSample2D(g_Texture2, v_TexCoordNoise.xy).rgb;
    gl_FragColor = texSample2D(g_Texture0, vUv + noise.xy * amp);
}
"#;
        let (out, _, _) = convert_we_glsl(src);
        assert!(
            out.contains("g_NoiseScale"),
            "g_NoiseScale should be injected:\n{out}"
        );
        assert!(
            out.contains("vUv * g_NoiseScale"),
            "v_TexCoordNoise.xy should be scaled by g_NoiseScale:\n{out}"
        );
    }
}

#[test]
fn test_fix_int_variable_casts_godrays() {
    let src = "\
const int sampleCount = 30;
const float sampleDrop = sampleCount-1.0;
for (int i = 0;
i<sampleCount; ++i) {
albedo += sample*(i/sampleDrop);
}";
    // Debug: check regex directly
    let re_int_decl = Regex::new(r"\bconst\s+int\s+(\w+)\b|\bint\s+(\w+)\b").unwrap();
    let vars: Vec<String> = re_int_decl
        .captures_iter(src)
        .filter_map(|c| c.get(1).or_else(|| c.get(2)))
        .map(|m| m.as_str().to_string())
        .collect();
    eprintln!("int_vars collected: {vars:?}");

    let out = fix_int_variable_casts(src);
    eprintln!("OUTPUT:\n{out}");
    assert!(
        out.contains("float(sampleCount)"),
        "sampleCount not wrapped: {out}"
    );
    assert!(out.contains("float(i)"), "i not wrapped: {out}");
}

#[test]
fn int_compound_assignment_target_is_not_cast() {
    let out = fix_int_variable_casts("int barLeft = 1;\nbarLeft *= int(step(0.5, 0.2));\nfloat y = barLeft * 2.0;");
    assert!(out.contains("barLeft *= int(step"), "{out}");
    assert!(!out.contains("float(barLeft) *="), "{out}");
    assert!(out.contains("float(barLeft) * 2.0"), "{out}");
}

#[test]
fn global_const_from_uniform_becomes_a_macro() {
    let src = "uniform float u_threshold;\nuniform float u_radius;\nconst float threshold = pow(u_threshold, 2.0);\nconst vec2 m = 1.0/iResolution*u_radius;\nconst float k = 0.5;\nvoid main() {\n    const float j = 1.0;\n}\n";
    let out = demote_uniform_global_consts(src);
    let undeclared = demote_uniform_global_consts("const float t = pow(u_gamma, 2.0);\n");
    assert!(undeclared.contains("#define t (pow(u_gamma, 2.0))"), "{undeclared}");
    assert!(out.contains("#define threshold (pow(u_threshold, 2.0))"), "{out}");
    assert!(out.contains("#define m (1.0/iResolution*u_radius)"), "{out}");
    assert!(out.contains("const float k = 0.5;"), "{out}");
    assert!(out.contains("    const float j = 1.0;"), "{out}");
}

#[test]
fn hlsl_vector_types_are_aliased() {
    // 2277917763's contrast_based_sharpness declares `float2` (HLSL); without
    // an alias it failed to compile and its layer washed out (2447343693).
    let src = "varying vec2 v_TexCoord;\nuniform sampler2D g_Texture0;\nvoid main() { float2 n = frac(v_TexCoord * 4.0); gl_FragColor = texSample2D(g_Texture0, n); }";
    let (out, _, _) = convert_we_glsl(src);
    assert_eq!(rename_hlsl_types("float2 a; float3x3 m; float2x3 k; myfloat2 z;"), "vec2 a; mat3 m; mat2x3 k; myfloat2 z;");
    for alias in ["#define float2 vec2", "#define float3 vec3", "#define float4 vec4", "#define float3x3 mat3"] {
        assert!(out.contains(alias), "missing {alias}");
    }
}

#[test]
fn define_iResolution_from_texelsize_is_dropped() {
    // `#define iResolution vec2(1./g_TexelSize.x, ...)` remaps to a
    // self-referential macro (`iResolution` in terms of itself) and must be
    // dropped — the harness `uniform vec2 iResolution` already holds screen size.
    let out = remap_line("#define iResolution vec2(1./g_TexelSize.x, 1./g_TexelSize.y)", false);
    assert!(out.trim().is_empty(), "should drop self-referential define: {out}");
    // A non-screen override (texture resolution) must be preserved.
    let kept = remap_line("#define iResolution g_Texture0Resolution.xy", false);
    assert!(kept.contains("iResolution"), "unrelated define must be kept: {kept}");
}

#[test]
fn texel_size_uniform_decl_is_dropped() {
    // `uniform vec2 g_TexelSize;` used to become `uniform;` (the name was
    // remapped to an expression but the declaration was kept).
    let src = "uniform vec2 g_TexelSize;\r\nvarying vec2 v_TexCoord;\nuniform sampler2D g_Texture0;\nvoid main() { gl_FragColor = texSample2D(g_Texture0, v_TexCoord + g_TexelSize); }";
    let (out, _, _) = convert_we_glsl(src);
    assert!(
        !out.lines().any(
            |l| l.trim_start().starts_with("uniform") && !l.contains(' ')
                || l.trim() == "uniform;"
                || l.contains("uniform vec2 (")
        ),
        "{out}"
    );
    assert!(
        out.contains("1.0/iResolution") && !out.contains("g_TexelSize"),
        "{out}"
    );
}

#[test]
fn replace_word_keeps_non_ascii() {
    assert_eq!(
        replace_word("// ── é g_Time ─", "g_Time", "iTime"),
        "// ── é iTime ─"
    );
}

#[test]
fn rotatevec2_call_is_not_treated_as_definition() {
    let src = "varying vec2 v_TexCoord;\nuniform sampler2D g_Texture0;\nvoid main() {\n\tvec2 d = v_TexCoord;\n\td = rotateVec2(d, 0.5);\n\tgl_FragColor = texSample2D(g_Texture0, d);\n}";
    let (out, _, _) = convert_we_glsl(src);
    assert!(out.contains("d = rotateVec2(d, 0.5);"), "{out}");
    assert!(
        out.contains("texture2D(iChannel0, d)") || out.contains("texture(iChannel0, d)"),
        "{out}"
    );
}

#[test]
fn texcoord_four_component_swizzle() {
    assert_eq!(remap_line("a = v_TexCoord.xyxy;", false), "a = vUv.xyxy;");
    assert_eq!(remap_line("a = v_TexCoord.xyzw;", false), "a = vUv.xyxy;");
    assert_eq!(remap_line("a = v_TexCoord.xy;", false), "a = vUv;");
}

#[test]
fn pointer_state_keeps_a_vec4_so_swizzles_compile() {
    // g_PointerState is a vec4; a scalar `0.0` replacement produced `0..z`
    // (`g_PointerState.z` -> `0.0.z`), a hard GLSL syntax error.
    let out = remap_line("float s = g_PointerState.z * 5.0;", false);
    assert!(
        out.contains("vec4(iMouse/iResolution, 0.0, 0.0).z"),
        "{out}"
    );
    assert!(!out.contains("0.."), "{out}");
}

#[test]
fn fragment_gl_position_maps_to_clip_space() {
    // WE fragment shaders read `gl_Position` (interpolated clip-space vertex
    // position); it is otherwise undeclared in a fragment shader.
    let out = remap_line("float rnd = noise(gl_Position.xy);", false);
    assert!(
        out.contains("noise(vec4(vUv * 2.0 - 1.0, 0.0, 1.0).xy)"),
        "{out}"
    );
}

#[test]
fn eval_condition_ignores_trailing_comments() {
    let mut vals = std::collections::HashMap::new();
    vals.insert("TYPE".to_string(), 0i64);
    // `4 // Cutout…` must not resolve to 0 (which would equal TYPE==0).
    assert!(!eval_condition("TYPE == 4 // Cutout square + 45° cut", &vals));
    assert!(eval_condition("TYPE == 0 // round", &vals));
    assert!(!eval_condition("TYPE == 1 // 45° cut", &vals));
}

#[test]
fn vec3_texcoord_is_inlined_only_when_divided_by_z() {
    let vertex = "attribute vec2 a_TexCoord;\nvarying vec3 v_TexCoord;\nvoid main() {\nv_TexCoord = vec3(a_TexCoord, 2.0);\n}\n";
    let aspect = "varying vec3 v_TexCoord;\nvoid main() {\ngl_FragColor = texture2D(g_Texture0, v_TexCoord.xy * v_TexCoord.z);\n}\n";
    assert!(inline_vertex_varyings(aspect, vertex, &HashMap::new()).is_none());
    let projective = "varying vec3 v_TexCoord;\nvoid main() {\ngl_FragColor = texture2D(g_Texture0, v_TexCoord.xy / v_TexCoord.z);\n}\n";
    let (out, _) = inline_vertex_varyings(projective, vertex, &HashMap::new()).expect("inlined");
    assert!(
        out.contains("_we_texCoord.y = _we_texCoord.z - _we_texCoord.y;"),
        "{out}"
    );
}

#[test]
fn vec4_sampling_coordinate_pairs_are_computed_top_down() {
    // clouds (1894798085): two cloud layers sampled through a vec4 local.
    let vertex = "attribute vec2 a_TexCoord;\nvarying vec4 v_TexCoord;\nvarying vec4 v_TexCoordClouds;\nuniform float g_Time;\nvoid main() {\nv_TexCoord = a_TexCoord.xyxy;\nv_TexCoordClouds.xy = (a_TexCoord + g_Time) * 1.5;\nv_TexCoordClouds.zw = a_TexCoord;\nv_TexCoordClouds.zw = vec2(-v_TexCoordClouds.w, v_TexCoordClouds.z);\n}\n";
    let frag = "varying vec4 v_TexCoord;\nvarying vec4 v_TexCoordClouds;\nvoid main() {\nvec4 c;\nc = v_TexCoordClouds;\nfloat a = texSample2DLod(g_Texture1, c.xy, 0.0).r;\nfloat b = texSample2DLod(g_Texture1, c.zw, 0.0).r;\ngl_FragColor = vec4(a * b);\n}\n";
    let (out, _) = inline_vertex_varyings(frag, vertex, &HashMap::new()).expect("inlined");
    assert!(out.contains("vec2(vUv.x, 1.0 - vUv.y)"), "{out}");
    assert!(
        out.contains("_we_v_TexCoordClouds.yw = 1.0 - _we_v_TexCoordClouds.yw;"),
        "{out}"
    );
}

#[test]
fn texcoord_spare_components_are_inlined_without_projective_flip() {
    // twirl (2932899046): aspect ratio in .z, animated angle in .w.
    let vertex = "uniform vec4 g_Texture0Resolution;\nuniform float g_Time;\nattribute vec2 a_TexCoord;\nvarying vec4 v_TexCoord;\nvoid main() {\nv_TexCoord.xy = a_TexCoord.xy;\nv_TexCoord.z = g_Texture0Resolution.z / g_Texture0Resolution.w;\nv_TexCoord.w = sin(g_Time);\n}\n";
    let frag = "varying vec4 v_TexCoord;\nvoid main() {\nvec2 t = v_TexCoord.xy * v_TexCoord.z * v_TexCoord.w;\ngl_FragColor = texture2D(g_Texture0, t);\n}\n";
    let (out, _) = inline_vertex_varyings(frag, vertex, &HashMap::new()).expect("inlined");
    assert!(
        out.contains("_we_texCoord.y = 1.0 - _we_texCoord.y;"),
        "{out}"
    );
    assert!(!out.contains("_we_texCoord.yw"), "{out}");
    // A .z the fragment never reads on its own keeps the vUv path.
    let sampled = "varying vec4 v_TexCoord;\nvoid main() {\ngl_FragColor = texture2D(g_Texture0, v_TexCoord.xy);\n}\n";
    assert!(inline_vertex_varyings(sampled, vertex, &HashMap::new()).is_none());
}

#[test]
fn user_bound_angle_is_converted_to_radians() {
    let decl = r#"uniform float g_Direction; // {"material":"scrolldirection","default":0,"conversion":"rad2deg"}"#;
    let bound = serde_json::json!({"user": "dir", "value": 90});
    let v = user_value_in_shader_units(decl, &bound);
    assert!((v.as_f64().unwrap() - std::f64::consts::FRAC_PI_2).abs() < 1e-9);
    // An authored value is already in radians.
    let fixed = serde_json::json!(1.5);
    assert_eq!(user_value_in_shader_units(decl, &fixed), fixed);
}

#[test]
fn mirrored_sampling_coordinate_is_computed_top_down() {
    let vsrc = "attribute vec2 a_TexCoord;\nvarying vec4 v_TexCoord;\nvarying vec2 v_ReflectedCoord;\nuniform float g_ReflectionOffset;\nvoid main() {\n\tv_TexCoord = a_TexCoord.xyxy;\n\tvec2 center = vec2(0.5, 0.5);\n\tvec2 delta = a_TexCoord - center;\n\tdelta.y += g_ReflectionOffset;\n\tdelta.y = -delta.y;\n\tv_ReflectedCoord = center + delta;\n}\n";
    let varyings = vec![
        ("vec4".to_string(), "v_TexCoord".to_string(), false),
        ("vec2".to_string(), "v_ReflectedCoord".to_string(), false),
    ];
    let frag = "void main() {\n\tvec4 a = texSample2D(g_Texture0, v_TexCoord.xy);\n\tvec2 r;\n\tr = v_ReflectedCoord;\n\tgl_FragColor = a + texSample2D(g_Texture0, r);\n}";
    assert_eq!(
        sampled_texcoord_varyings(vsrc, frag, &varyings),
        vec!["v_ReflectedCoord"]
    );
    // Used in fragment maths rather than sampled: left alone.
    let frag = "void main() { gl_FragColor = vec4(v_ReflectedCoord, 0.0, 1.0); }";
    assert!(sampled_texcoord_varyings(vsrc, frag, &varyings).is_empty());
    // A body whose macros already read vUv is not flipped (1937987818).
    let body = "v_ReflectedCoord = vec2(vUv.x * 2.0, vUv.y);\n";
    let frag = "void main() { gl_FragColor = texSample2D(g_Texture0, v_ReflectedCoord); }";
    assert!(sampled_texcoord_varyings(body, frag, &varyings).is_empty());
}

#[test]
fn projective_effect_coordinate_reads_top_down() {
    let vertex = "uniform vec2 g_Point0;\nattribute vec2 a_TexCoord;\nvarying vec4 v_TexCoord;\nvarying vec3 v_TexCoordFx;\nvoid main() {\nmat3 xform = inverse(squareToQuad(g_Point0, g_Point0, g_Point0, g_Point0));\nv_TexCoord = a_TexCoord.xyxy;\nv_TexCoordFx = mul(vec3(a_TexCoord.xy, 1.0), xform);\n}\n";
    let frag = "varying vec3 v_TexCoordFx;\nvoid main() {\nvec2 fx = v_TexCoordFx.xy / v_TexCoordFx.z;\ngl_FragColor = vec4(fx, 0.0, 1.0);\n}\n";
    let (out, _) = inline_vertex_varyings(frag, vertex, &HashMap::new()).expect("inlined");
    assert!(
        out.contains("vec2 a_TexCoord = vec2(vUv.x, 1.0 - vUv.y);"),
        "{out}"
    );
    assert!(!out.contains("_we_v_TexCoordFx.y = "), "{out}");
    // A *Perspective coordinate keeps vUv.
    let vertex = vertex.replace("v_TexCoordFx", "v_TexCoordPerspective");
    let frag = frag.replace("v_TexCoordFx", "v_TexCoordPerspective");
    let (out, _) = inline_vertex_varyings(&frag, &vertex, &HashMap::new()).expect("inlined");
    assert!(out.contains("vec2 a_TexCoord = vUv;"), "{out}");
}

#[test]
fn moved_texcoord_is_inlined_top_down_with_layer_sizes() {
    let vertex = "uniform vec4 g_Texture0Resolution;\nuniform vec4 g_Texture1Resolution;\nattribute vec2 a_TexCoord;\nvarying vec4 v_TexCoord;\nvoid main() {\nv_TexCoord.xy = a_TexCoord;\nv_TexCoord.zw = a_TexCoord;\nv_TexCoord.zw -= vec2(10.0) / g_Texture0Resolution.zw;\n}\n";
    let frag = "varying vec4 v_TexCoord;\nvoid main() {\ngl_FragColor = texture2D(g_Texture0, v_TexCoord.xy) + texture2D(g_Texture1, v_TexCoord.zw);\n}\n";
    let (out, names) = inline_vertex_varyings(frag, vertex, &HashMap::new()).expect("inlined");
    assert_eq!(names, vec!["v_TexCoord".to_string()]);
    assert!(
        out.contains("vec2 a_TexCoord = vec2(vUv.x, 1.0 - vUv.y);"),
        "{out}"
    );
    assert!(
        out.contains("_we_texCoord.zw -= vec2(10.0) / _we_layerSize0.xy;"),
        "{out}"
    );
    assert!(
        out.contains("_we_texCoord.yw = 1.0 - _we_texCoord.yw;"),
        "{out}"
    );
    assert!(
        out.contains("texture2D(g_Texture1, _we_texCoord.zw)"),
        "{out}"
    );
    // A plain copy keeps the vUv path.
    let plain = "attribute vec2 a_TexCoord;\nvarying vec4 v_TexCoord;\nvoid main() {\nv_TexCoord.xy = a_TexCoord;\nv_TexCoord.zw = a_TexCoord;\n}\n";
    assert!(inline_vertex_varyings(frag, plain, &HashMap::new()).is_none());
}

#[test]
fn only_preamble_math_constants_are_stripped() {
    let src = "#define M_PI 3.25\n#define M_E 2.5\n#define M_PI_D2 1.5707963\t// PI / 2\nvoid main() { gl_FragColor = vec4(M_PI_D2 * M_E); }\n";
    let (out, _, _) = convert_we_glsl(src);
    assert!(out.contains("#define M_PI_D2 1.5707963"), "{out}");
    assert!(!out.contains("#define M_E 2.5"), "{out}");
    assert!(!out.contains("#define M_PI 3.25"), "{out}");
}

#[test]
fn written_uv_reads_a_writable_copy() {
    let body = "float f() { return vUv.x; }\nvoid main() {\nvUv.y += 0.1;\ngl_FragColor = vec4(vUv, 0.0, 1.0);\n}\n";
    let out = writable_uv(body);
    let main_at = out.find("void main").unwrap();
    assert!(out[..main_at].contains("#define vUv _we_uv"));
    assert!(out.find("float f()").unwrap() < out.find("#define vUv").unwrap());
    assert!(out[main_at..].contains("_we_uv = _we_inputUv();"));
    let untouched = "void main() {\nvec2 p = vUv;\nfloat k = vUv.x == 0.5 ? 1.0 : 0.0;\n}\n";
    assert_eq!(writable_uv(untouched), untouched);
}

#[test]
fn eval_condition_compares_relationally() {
    let mut vals = std::collections::HashMap::new();
    vals.insert("AA_VERSION".to_string(), 2i64);
    assert!(eval_condition("AA_VERSION >= 2", &vals));
    assert!(!eval_condition("AA_VERSION >= 3", &vals));
    assert!(eval_condition("AA_VERSION <= 2", &vals));
    assert!(eval_condition("AA_VERSION > 1 && AA_VERSION < 3", &vals));
    assert!(!eval_condition("AA_VERSION > 2", &vals));
    let src = "#if AA_VERSION >= 2\nuniform float g_A;\n#endif\n#if AA_VERSION > 2\nuniform float g_B;\n#endif\n";
    let out = evaluate_preprocessor(src, &vals);
    assert!(out.contains("g_A") && !out.contains("g_B"));
}

#[test]
fn preprocessor_ignores_directives_in_block_comments() {
    let src = "#define K 1\n/*#if K == 1\n#define S 3.0\n#endif\n#if K == 2\n#define S 5.0\n#endif*/\nuniform float u; // {\"material\":\"a/*b\"}\nvoid main() {}\n";
    let out = evaluate_preprocessor(src, &std::collections::HashMap::new());
    assert!(out.contains("void main() {}"), "{out}");
    assert!(out.contains("// {\"material\":\"a/*b\"}"), "{out}");
    assert!(!out.contains("5.0"), "{out}");
}

#[test]
fn parallax_position_starts_centred() {
    let src = "uniform vec2 g_ParallaxPosition;\nvoid main() { vec2 p = g_ParallaxPosition * 2.0 - 1.0; gl_FragColor = vec4(p, 0.0, 1.0); }\n";
    let (out, _, _) = convert_we_glsl(src);
    assert!(out.contains("vec2 g_ParallaxPosition = vec2(0.5, 0.5);"), "{out}");
}

#[test]
fn engine_global_arrays_stay_arrays() {
    let src = "uniform vec3 g_LightsPosition[4];\nvoid main() { vec3 p = g_LightsPosition[0]; gl_FragColor = vec4(p, 1.0); }\n";
    let (out, _, _) = convert_we_glsl(src);
    assert!(out.contains("vec3 g_LightsPosition[4] = vec3[4]("), "{out}");
}

#[test]
fn untyped_vec4_in_unit_range_is_not_a_colour() {
    let src = "uniform vec4 g_PerspectiveVars; // {\"material\":\"warp\",\"default\":\"0 0 0 0\"}\nvoid main() { gl_FragColor = vec4(g_PerspectiveVars.w); }\n";
    let (out, props, _) = convert_we_glsl(src);
    assert!(!props.values().any(|p| matches!(p, PropertyDef::Color { .. })), "{props:?}");
    assert!(out.contains("vec4 g_PerspectiveVars"), "{out}");
}

#[test]
fn empty_value_function_returns_zero() {
    let out = return_from_empty_functions("vec3 ShadowMask(vec2 uv) {\n\n}\nvoid main() {\n}\nint k() {}");
    assert!(out.contains("vec3 ShadowMask(vec2 uv) { return vec3(0.0); }"), "{out}");
    assert!(out.contains("int k() { return int(0); }"), "{out}");
    assert!(out.contains("void main() {\n}"), "{out}");
}

#[test]
fn brace_array_initializer_becomes_constructor() {
    let out = brace_array_initializers_to_constructors("const vec2 k[N] = { vec2(0.0, 0.0),\n vec2(-1, 0.0), };\nfloat w[2] = {1.0, 2.0};");
    assert!(out.contains("const vec2 k[N] = vec2[N](vec2(0.0, 0.0),\n vec2(-1, 0.0));"), "{out}");
    assert!(out.contains("float w[2] = float[2](1.0, 2.0);"), "{out}");
}

#[test]
fn vector_macro_is_truncated_into_a_float() {
    let src = "uniform float u_k; // {\"material\":\"k\",\"default\":1}\n#define cs (vec3(1.0, 2.0, 3.0) * u_k)\nvoid main() { float d = 0.5; float t = exp(-d * cs); gl_FragColor = vec4(t); }\n";
    let (out, _, _) = convert_we_glsl(src);
    assert!(out.replace(' ', "").contains("floatt=exp(-d*cs).x;") || out.replace(' ', "").contains("floatt=(exp(-d*cs)).x;"), "{out}");
}

#[test]
fn macro_int_over_uniform_becomes_float() {
    let out = fix_int_float_arithmetic("#define c (vec3(pow(380 / u_w.r, 4.0)) * 2)\n#define N 4 / u_k\n");
    assert!(out.contains("pow(380.0 / u_w.r, 4.0)"), "{out}");
    assert!(out.contains("#define N 4 / u_k"), "{out}");
    let out = fix_int_float_arithmetic("#define M_D_PI_2 1 / M_PI_2\n");
    assert!(out.contains("#define M_D_PI_2 1.0 / M_PI_2"), "{out}");
}

#[test]
fn lod_sampling_takes_an_int_lod() {
    assert!(WE_COMPAT_PREAMBLE.contains("textureLod(s, uv, float(lod))"));
}

#[test]
fn preprocessor_handles_else_with_trailing_comment() {
    let src = "#if FOO\nint a = 1;\n#else // the other branch\nint a = 2;\n#endif\n";
    let mut combos = std::collections::HashMap::new();
    combos.insert("FOO".to_string(), 0i64);
    let out = evaluate_preprocessor(src, &combos);
    assert!(out.contains("int a = 2;"), "{out}");
    assert!(!out.contains("int a = 1;"), "{out}");
}

#[test]
fn int_cast_does_not_mangle_swizzle_components() {
    // `hsl.x`/`hsl.y` are vec3 swizzles, not the int variables `x`/`y` declared
    // elsewhere. Wrapping them produced `hsl.float(x)` (invalid method syntax).
    let body = "int x = 0;\nint y = 1;\nvec3 f(vec3 hsl) {\n    return hsl.x + hsl.y - hsl.y * hsl.z;\n}";
    let out = fix_int_variable_casts(body);
    assert!(out.contains("hsl.x + hsl.y - hsl.y * hsl.z"), "{out}");
    assert!(!out.contains("hsl.float"), "{out}");
}

#[test]
fn hoists_defines_out_of_function_bodies() {
    let src = "uniform float u;\nfloat f(float x)\n{\n#define K 2.0\n    return x * K;\n}\nvoid main() {\n    float a = f(u);\n}";
    let out = hoist_body_directives(src);
    assert_eq!(out.lines().nth(1), Some("#define K 2.0"), "{out}");
    use glsl::parser::Parse;
    assert!(TranslationUnit::parse(&out).is_ok(), "{out}");
}

#[test]
fn scripted_vector_uniform_stays_a_uniform() {
    let frag = "uniform vec2 g_Point0; // {\"material\":\"point0\",\"default\":\"0 0\"}\nuniform vec2 g_Point1; // {\"material\":\"point1\",\"default\":\"1 0\"}\nvoid main() {\ngl_FragColor = vec4(g_Point0, g_Point1);\n}\n";
    let ctx = WeGlslContext {
        const_shader_values: [
            (
                "point0".to_string(),
                serde_json::json!({"script": "export function update(v) { return v; }", "value": "0.25 0.5"}),
            ),
            ("point1".to_string(), serde_json::json!("0.75 0.5")),
        ]
        .into_iter()
        .collect(),
        ..Default::default()
    };
    let (out, props, _) = convert_we_glsl_ctx(frag, &ctx);
    // The scripted point is the harness's uniform, seeded with its value;
    // the plain one is still baked.
    assert!(!out.contains("vec2 g_Point0 ="), "{out}");
    assert!(out.contains("vec2 g_Point1 = vec2(0.75, 0.5);"), "{out}");
    match props.get("g_Point0") {
        Some(PropertyDef::Vector {
            default, uniform, ..
        }) => {
            assert_eq!(default, &vec![0.25, 0.5]);
            assert_eq!(uniform.as_deref(), Some("g_Point0"));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(props["g_Point0"].glsl_type(), Some("vec2"));
    assert!(scripted_material_uniforms(frag, &ctx).contains_key("g_Point0"));
}

#[test]
fn material_user_alpha_becomes_a_property_times_opacity() {
    let frag = "uniform float g_UserAlpha; // {\"material\":\"alpha\",\"default\":1}\nvoid main() {\ngl_FragColor = vec4(g_UserAlpha);\n}\n";
    let unset = HashMap::new();
    assert_eq!(material_user_alpha(frag, &unset), frag);
    let set: HashMap<String, JsonValue> = [("alpha".to_string(), serde_json::json!(0.25))]
        .into_iter()
        .collect();
    let out = material_user_alpha(frag, &set);
    assert!(out.contains("uniform float g_MaterialAlpha; // {"), "{out}");
    assert!(
        out.contains("vec4((g_UserAlpha * g_MaterialAlpha))"),
        "{out}"
    );
    let ctx = WeGlslContext {
        const_shader_values: set,
        ..Default::default()
    };
    let (_, props, _) = convert_we_glsl_ctx(&out, &ctx);
    match props.get("g_MaterialAlpha") {
        Some(PropertyDef::Slider { default, .. }) => assert_eq!(*default, 0.25),
        other => panic!("{other:?}"),
    }
}
