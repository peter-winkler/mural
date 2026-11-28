//! WE vertex shader reader and GLSL ES 3.00 converter.

use std::collections::HashMap;
use std::path::Path;

use super::assets;
use super::shader::{evaluate_preprocessor, fix_int_float_arithmetic, parse_combo_defaults};
use crate::wallpaper::pkg::PkgArchive;

/// Convert a WE vertex shader to Mural-compatible GLSL ES 3.00.
///
/// Returns the converted vertex shader source, or None if the .vert file
/// is not found in the pkg or assets directory.
pub fn read_and_convert_vertex_shader(
    pkg: &mut PkgArchive,
    shader_stem: &str,
    assets_dir: Option<&Path>,
    we_dir: Option<&Path>,
) -> Option<String> {
    let vert_path = format!("shaders/{}.vert", shader_stem);
    let src = if let Ok(Some(bytes)) = pkg.read_file(&vert_path) {
        String::from_utf8_lossy(&bytes).into_owned()
    } else if let Some(assets) = assets_dir {
        let path = assets.join("shaders").join(format!("{}.vert", shader_stem));
        if path.exists() {
            std::fs::read_to_string(&path).ok()?
        } else {
            return None;
        }
    } else if let Some(we_dir) = we_dir {
        let path = we_dir.join("shaders").join(format!("{}.vert", shader_stem));
        if path.exists() {
            std::fs::read_to_string(&path).ok()?
        } else {
            return None;
        }
    } else {
        return None;
    };

    Some(convert_we_vertex(&src, assets_dir))
}

/// Convert a WE vertex shader source to GLSL ES 3.00 compatible source.
pub fn convert_we_vertex(src: &str, assets_dir: Option<&Path>) -> String {
    // Resolve #includes
    let base_dir = assets_dir.unwrap_or_else(|| Path::new("."));
    let (resolved_src, _warnings) = assets::resolve_includes(src, base_dir, assets_dir);

    // Parse COMBO defaults, then evaluate #if/#else/#endif blocks
    let mut combos: HashMap<String, i64> = parse_combo_defaults(&resolved_src);
    // WE effect vertex shaders commonly gate on MASK and PERSPECTIVE; default both to 0
    combos.entry("MASK".to_string()).or_insert(0);
    combos.entry("PERSPECTIVE".to_string()).or_insert(0);
    let resolved_src = evaluate_preprocessor(&resolved_src, &combos);

    let mut out = Vec::new();

    for line in resolved_src.lines() {
        let t = line.trim();

        // Drop precision declarations (harness sets these)
        if t.starts_with("precision ") && t.ends_with(';') {
            continue;
        }

        // Drop attribute/varying declarations — harness provides in/out
        if t.starts_with("attribute ") {
            continue;
        }

        // Convert varying declarations: varying → local variable.
        // We do NOT emit "out" varyings because the fragment shader uses preamble
        // stubs (e.g. #define v_TexCoordRipple ...) rather than matching "in" declarations.
        // Emitting unmatched vertex outputs causes GLSL link errors.
        if t.starts_with("varying ") {
            let local = line.replacen("varying ", "", 1);
            out.push(local);
            continue;
        }

        // Drop sampler uniforms provided by harness
        if t.starts_with("uniform ") && t.contains("sampler2D") && t.contains("g_Texture") {
            continue;
        }

        // Drop engine-internal uniforms
        let engine_uniforms = [
            "g_Time",
            "g_Resolution",
            "g_ModelViewProjectionMatrix",
            "g_ModelViewProjectionMatrixInverse",
            "g_EffectTextureProjectionMatrix",
            "g_LayerModelMatrix",
            "g_ModelMatrix",
            "g_PointerPosition",
            "g_PointerPositionLast",
            "g_PointerState",
            "g_Frametime",
            "g_Screen",
            // g_TextureNResolution: declared vec4 in WE vertex shaders but vec2 in the
            // harness fragment preamble — dropping avoids a type-mismatch link error.
            "g_Texture0Resolution",
            "g_Texture1Resolution",
            "g_Texture2Resolution",
            "g_Texture3Resolution",
            "g_Texture4Resolution",
            "g_Texture5Resolution",
            "g_Texture6Resolution",
            "g_Texture7Resolution",
        ];
        if t.starts_with("uniform ") && engine_uniforms.iter().any(|n| t.contains(n)) {
            continue;
        }

        // Drop [COMBO] annotations
        if t.starts_with("// [COMBO]") {
            continue;
        }

        // Drop version directives (harness provides version)
        if t.starts_with("#version") {
            continue;
        }

        // Remap identifiers
        let mut s = line.to_string();
        s = s.replace("g_Time", "iTime");
        s = s.replace("g_Resolution", "iResolution");
        s = s.replace("g_PointerPosition", "(iMouse/iResolution)");
        s = s.replace("g_PointerPositionLast", "(iMouse/iResolution)");
        s = s.replace("g_Frametime", "(1.0/60.0)");
        // Replace MVP matrix usages with identity (we handle geometry in the harness)
        s = s.replace("g_ModelViewProjectionMatrix", "mat4(1.0)");
        s = s.replace("g_ModelViewProjectionMatrixInverse", "mat4(1.0)");
        s = s.replace("g_EffectTextureProjectionMatrixInverse", "mat4(1.0)");
        s = s.replace("g_EffectTextureProjectionMatrix", "mat4(1.0)");
        s = s.replace("g_LayerModelMatrix", "mat4(1.0)");
        s = s.replace("g_ModelMatrix", "mat4(1.0)");
        // Texture references
        for i in (0..=9usize).rev() {
            s = s.replace(&format!("g_Texture{}", i), &format!("iChannel{}", i));
        }
        // CAST macros — vertex shaders use the same WE CAST2/3/4/3X3 convention
        s = s.replace("CAST3X3(", "mat3(");
        s = s.replace("CAST4(", "vec4(");
        s = s.replace("CAST3(", "vec3(");
        s = s.replace("CAST2(", "vec2(");

        out.push(s);
    }

    // Wrap with required preamble.
    // squareToQuad is a WE built-in that maps a particle quad vertex to clip space;
    // we treat it as a passthrough since our geometry is already in NDC.
    // Apply int→float fixes before wrapping: WE vertex shaders assign integer
    // literals to float swizzle components (e.g. `v_TexCoord.w = 0;`).
    let mut body = fix_int_float_arithmetic(&out.join("\n"));
    // Ensure vUv is assigned — WE vertex shaders write to v_TexCoord.xy, not vUv.
    // If no explicit vUv assignment is present, inject one at the top of main().
    if !body.contains("vUv =") && !body.contains("vUv=") {
        if let Some(main_pos) = body.find("void main()") {
            if let Some(brace_off) = body[main_pos..].find('{') {
                let insert_at = main_pos + brace_off + 1;
                body.insert_str(insert_at, "\nvUv = a_TexCoord;");
            }
        }
    }
    format!(
        "#version 300 es\n\
         precision highp float;\n\
         // The harness provides a single VBO bound to `aPos` (vec2, NDC [-1,1]).\n\
         // We alias the WE attribute names so shader body code compiles unchanged.\n\
         in vec2 aPos;\n\
         #define a_Position vec3(aPos, 0.0)\n\
         #define a_TexCoord (aPos * 0.5 + 0.5)\n\
         out vec2 vUv;\n\
         uniform mat4 uTransform;\n\
         uniform float iTime;\n\
         uniform vec2 iResolution;\n\
         uniform vec2 iMouse;\n\
         // WE built-in stubs\n\
         vec4 squareToQuad(vec4 p) {{ return p; }}\n\
         vec4 squareToQuad(vec2 p) {{ return vec4(p, 0.0, 1.0); }}\n\
         vec2 rotateVec2(vec2 v, float a) {{\n\
             float s = sin(a); float c = cos(a);\n\
             return vec2(v.x * c - v.y * s, v.x * s + v.y * c);\n\
         }}\n\
         // HLSL mul() → GLSL matrix multiplication\n\
         vec4 mul(mat4 m, vec4 v) {{ return m * v; }}\n\
         vec3 mul(mat3 m, vec3 v) {{ return m * v; }}\n\
         vec4 mul(vec4 v, mat4 m) {{ return v * m; }}\n\
         vec3 mul(vec3 v, mat3 m) {{ return v * m; }}\n\
         mat4 mul(mat4 a, mat4 b) {{ return a * b; }}\n\
         \n\
         {body}\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_convert_we_vertex_strips_version_and_precision() {
        let src =
            "#version 120\nprecision mediump float;\nvoid main() { gl_Position = vec4(0.0); }\n";
        let out = convert_we_vertex(src, None);
        // Only the harness-injected #version 300 es should appear, not the original
        assert_eq!(out.matches("#version").count(), 1);
        assert!(out.starts_with("#version 300 es"));
        assert!(!out.contains("precision mediump"));
        assert!(out.contains("void main()"));
    }

    #[test]
    fn test_convert_we_vertex_remaps_g_time() {
        let src = "void main() { float t = g_Time; }\n";
        let out = convert_we_vertex(src, None);
        assert!(out.contains("iTime"));
        assert!(!out.contains("g_Time"));
    }

    #[test]
    fn test_convert_we_vertex_converts_varying_to_local() {
        let src = "varying vec2 v_TexCoord;\nvoid main() {}\n";
        let out = convert_we_vertex(src, None);
        // varying → local variable; must NOT emit an "out" qualifier (would cause link error
        // because the fragment shader uses preamble stubs, not matching "in" declarations)
        assert!(out.contains("vec2 v_TexCoord;"));
        assert!(!out.contains("varying "));
        assert!(!out.contains("out vec2 v_TexCoord;"));
    }

    #[test]
    fn test_convert_we_vertex_drops_attribute() {
        let src = "attribute vec3 a_Position;\nvoid main() {}\n";
        let out = convert_we_vertex(src, None);
        // The attribute line should be dropped (harness provides aPos as the only VBO)
        assert!(!out.contains("attribute vec3 a_Position;"));
        // Preamble should declare aPos and alias macros
        assert!(out.contains("in vec2 aPos;"));
        assert!(out.contains("#define a_Position"));
        assert!(out.contains("#define a_TexCoord"));
    }

    #[test]
    fn test_convert_we_vertex_drops_engine_uniforms() {
        let src =
            "uniform mat4 g_ModelViewProjectionMatrix;\nuniform float g_Time;\nvoid main() {}\n";
        let out = convert_we_vertex(src, None);
        assert!(!out.contains("uniform mat4 g_ModelViewProjectionMatrix;"));
        assert!(!out.contains("uniform float g_Time;"));
    }

    #[test]
    fn test_convert_we_vertex_replaces_mvp_in_body() {
        let src =
            "void main() { gl_Position = g_ModelViewProjectionMatrix * vec4(a_Position, 1.0); }\n";
        let out = convert_we_vertex(src, None);
        assert!(!out.contains("g_ModelViewProjectionMatrix"));
        assert!(out.contains("mat4(1.0)"));
    }

    #[test]
    fn test_convert_we_vertex_evaluates_mask_combo() {
        let src = "// [COMBO] {\"combo\":\"MASK\",\"default\":0}\n\
                   #if MASK\nfloat masked = 1.0;\n#else\nfloat masked = 0.0;\n#endif\n\
                   void main() {}\n";
        let out = convert_we_vertex(src, None);
        // MASK defaults to 0, so #else branch should be kept
        assert!(out.contains("float masked = 0.0;"));
        assert!(!out.contains("float masked = 1.0;"));
        assert!(!out.contains("#if MASK"));
    }

    #[test]
    fn test_convert_we_vertex_defines_square_to_quad() {
        let src = "void main() { gl_Position = squareToQuad(vec4(0.0)); }\n";
        let out = convert_we_vertex(src, None);
        assert!(out.contains("vec4 squareToQuad(vec4 p)"));
    }

    #[test]
    fn test_convert_we_vertex_has_version_300_es() {
        let src = "void main() {}\n";
        let out = convert_we_vertex(src, None);
        assert!(out.starts_with("#version 300 es"));
    }

    #[test]
    fn test_convert_we_vertex_endif_with_comment() {
        // #endif // COMMENT should not leak through to the GLSL output
        let src = "// [COMBO] {\"combo\":\"MASK\",\"default\":0}\n\
                   #if MASK\nfloat x = 1.0;\n#endif // MASK\nvoid main() {}\n";
        let out = convert_we_vertex(src, None);
        assert!(!out.contains("#endif"), "orphaned #endif found: {out}");
        assert!(!out.contains("#if MASK"), "orphaned #if found: {out}");
    }

    #[test]
    fn test_convert_we_vertex_includes_mul_stub() {
        let out = convert_we_vertex("void main() {}\n", None);
        assert!(out.contains("vec4 mul(mat4 m, vec4 v)"));
    }

    #[test]
    fn test_convert_we_vertex_includes_rotate_vec2() {
        let out = convert_we_vertex("void main() {}\n", None);
        assert!(out.contains("vec2 rotateVec2("));
    }

    #[test]
    fn test_convert_we_vertex_cast_macros_replaced() {
        // foliage4.vert uses CAST2(1) — must become vec2(1) not an undefined CAST2 call
        let src = "void main() { vec2 leafUVs = CAST2(1); vec3 c = CAST3(0.5); }\n";
        let out = convert_we_vertex(src, None);
        assert!(!out.contains("CAST2"), "CAST2 not replaced: {out}");
        assert!(!out.contains("CAST3"), "CAST3 not replaced: {out}");
        assert!(out.contains("vec2("), "{out}");
        assert!(out.contains("vec3("), "{out}");
    }

    #[test]
    fn test_convert_we_vertex_swizzle_int_assignment() {
        // godrays_gaussian.vert has `v_TexCoord.z = 0;` — int literal assigned to float component
        let src = "varying vec4 v_TexCoord;\nvoid main() { v_TexCoord.z = 0; v_TexCoord.w = 1; }\n";
        let out = convert_we_vertex(src, None);
        assert!(out.contains("v_TexCoord.z = 0.0;"), "z not fixed: {out}");
        assert!(out.contains("v_TexCoord.w = 1.0;"), "w not fixed: {out}");
    }

    #[test]
    fn test_convert_we_vertex_cast3x3_replaced() {
        // depthparallax.vert uses CAST3X3(mat) to construct a mat3
        let src = "void main() { mat3 rot = CAST3X3(g_EffectTextureProjectionMatrixInverse); }\n";
        let out = convert_we_vertex(src, None);
        assert!(!out.contains("CAST3X3"), "CAST3X3 not replaced: {out}");
        assert!(out.contains("mat3("), "{out}");
    }

    #[test]
    fn test_convert_we_vertex_effect_projection_matrix_replaced() {
        let src = "uniform mat4 g_EffectTextureProjectionMatrixInverse;\nvoid main() { mat3 m = mat3(g_EffectTextureProjectionMatrixInverse); }\n";
        let out = convert_we_vertex(src, None);
        assert!(
            !out.contains("g_EffectTextureProjectionMatrixInverse"),
            "matrix not replaced: {out}"
        );
        assert!(out.contains("mat4(1.0)"), "{out}");
    }

    #[test]
    fn test_convert_we_vertex_injects_vuv_if_missing() {
        // WE vertex shaders set v_TexCoord.xy but not vUv — harness needs vUv set
        let src = "varying vec4 v_TexCoord;\nvoid main() {\ngl_Position = vec4(a_Position, 1.0);\nv_TexCoord.xy = a_TexCoord;\n}\n";
        let out = convert_we_vertex(src, None);
        assert!(out.contains("vUv = a_TexCoord;"), "vUv not injected: {out}");
    }
}
