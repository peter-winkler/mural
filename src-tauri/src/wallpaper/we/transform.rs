//! WE coordinate system → Mural normalised transform conversion.

use crate::wallpaper::manifest::LayerTransform;

/// Parse a WE vec2 value, accepting strings, arrays, and nested property-bound
/// `{ "value": ... }` wrappers. A scalar is applied to both axes.
pub fn parse_we_vec2(v: &serde_json::Value) -> Option<[f64; 2]> {
    let v = v.get("value").unwrap_or(v);
    if let Some(n) = crate::wallpaper::we::types::we_value_to_f64(v) {
        return Some([n, n]);
    }
    let parts: Vec<f64> = match v {
        serde_json::Value::String(s) => s
            .split_whitespace()
            .filter_map(|p| p.parse().ok())
            .collect(),
        serde_json::Value::Array(a) => a
            .iter()
            .filter_map(crate::wallpaper::we::types::we_value_to_f64)
            .collect(),
        _ => return None,
    };
    match parts.as_slice() {
        [x, y, ..] => Some([*x, *y]),
        [v] => Some([*v, *v]),
        _ => None,
    }
}

/// Parse a WE vec3 value, which may be a space-separated string `"x y z"` or a
/// JSON array `[x, y, z]`.  Returns `None` if the value is absent or unparseable.
pub fn parse_we_vec3(v: &serde_json::Value) -> Option<[f64; 3]> {
    // Animated, user-bound and scripted transforms are objects
    // (`{"animation": ..., "value": "1920 3840 0"}`, `{"user": ..., "value": ...}`,
    // `{"script": ..., "value": ...}`) whose `value` is the authored base.
    // Without this, 2862403717's background fell back to the canvas centre.
    let v = v.get("value").unwrap_or(v);
    if let Some(s) = v.as_str() {
        let parts: Vec<f64> = s
            .split_whitespace()
            .filter_map(|p| p.parse().ok())
            .collect();
        if parts.len() >= 3 {
            return Some([parts[0], parts[1], parts[2]]);
        }
    }
    if let Some(arr) = v.as_array() {
        if arr.len() >= 3 {
            let x = arr[0].as_f64()?;
            let y = arr[1].as_f64()?;
            let z = arr[2].as_f64()?;
            return Some([x, y, z]);
        }
    }
    None
}

/// Convert WE object transform to Mural normalised [0,1] transform.
///
/// WE coordinate system: origin at BOTTOM-LEFT (0,0), Y increases upward
/// (verified against Wallpaper Engine renders: an object at y = 0.72·height
/// appears in the upper part of the screen). `origin` values are absolute pixel
/// positions on the canvas (e.g. the centre of a 1920×1080 canvas is
/// "960.0 540.0 0.0").
///
/// Mural coordinate system: origin at BOTTOM-LEFT (0,0), Y increases upward.
pub fn we_transform_to_mural(
    origin: &serde_json::Value,
    scale: &serde_json::Value,
    angles: &serde_json::Value,
    canvas_w: f64,
    canvas_h: f64,
) -> LayerTransform {
    let [ox, oy, _] = parse_we_vec3(origin).unwrap_or([canvas_w / 2.0, canvas_h / 2.0, 0.0]);
    let [sx, sy, _] = parse_we_vec3(scale).unwrap_or([1.0, 1.0, 1.0]);
    let [_, _, rz] = parse_we_vec3(angles).unwrap_or([0.0, 0.0, 0.0]);

    // Normalise pixel position to [0,1]; both systems are y-up.
    let nx = ox / canvas_w;
    let ny = oy / canvas_h;

    // WE stores the Z angle in radians, counter-clockwise positive (y-up).
    // Mural's rotation is in degrees and the harness applies it the same way
    // (a standard rotation matrix in y-up clip space).
    LayerTransform {
        origin: [nx, ny],
        scale: [keep_nonzero(sx), keep_nonzero(sy)],
        rotation: rz.to_degrees(),
        anchor: [0.5, 0.5],
    }
}

/// A scale factor kept away from zero but with its sign: WE mirrors a layer
/// with a negative scale (3415190399's fog at "-4 3"), which the harness's
/// transform matrix draws as a flip. Clamping to positive collapsed it.
fn keep_nonzero(s: f64) -> f64 {
    if s.abs() < 0.0001 {
        0.0001_f64.copysign(s)
    } else {
        s
    }
}

/// Mural anchor (y-up, [0,1] of the layer) for a WE `alignment`: the named
/// edge sits at `origin`. 3415190399's off-screen letterbox bars ("bottom" at
/// y = 1570 of 1440) otherwise covered the whole scene in black.
pub fn we_alignment_anchor(alignment: &serde_json::Value) -> [f64; 2] {
    let a = alignment.as_str().unwrap_or("").to_ascii_lowercase();
    let x = if a.contains("left") { 0.0 } else if a.contains("right") { 1.0 } else { 0.5 };
    let y = if a.contains("bottom") { 0.0 } else if a.contains("top") { 1.0 } else { 0.5 };
    [x, y]
}

/// Parse a WE `size` ("w h", or an array of two numbers) in scene pixels.
pub fn parse_we_size(v: &serde_json::Value) -> Option<[f64; 2]> {
    let v = v.get("value").unwrap_or(v); // property-bound form
    let parts: Vec<f64> = match v {
        serde_json::Value::String(s) => s
            .split_whitespace()
            .filter_map(|p| p.parse().ok())
            .collect(),
        serde_json::Value::Array(a) => a.iter().filter_map(|x| x.as_f64()).collect(),
        _ => return None,
    };
    (parts.len() >= 2 && parts[0] > 0.0 && parts[1] > 0.0).then(|| [parts[0], parts[1]])
}

/// Like [`we_transform_to_mural`], but for an object with a pixel `size`.
/// WE draws such an object `size × scale` pixels large; Mural's `scale` is
/// relative to the full canvas, so it becomes `size × scale / canvas`.
/// Returns `None` when the object has no usable size.
pub fn we_sized_transform(
    origin: &serde_json::Value,
    scale: &serde_json::Value,
    angles: &serde_json::Value,
    size: &serde_json::Value,
    canvas_w: f64,
    canvas_h: f64,
) -> Option<LayerTransform> {
    let [w, h] = parse_we_size(size)?;
    let mut t = we_transform_to_mural(origin, scale, angles, canvas_w, canvas_h);
    t.scale = [
        keep_nonzero(t.scale[0] * w / canvas_w),
        keep_nonzero(t.scale[1] * h / canvas_h),
    ];
    Some(t)
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alignment_names_the_edge_at_origin() {
        let j = |s: &str| serde_json::Value::String(s.into());
        assert_eq!(we_alignment_anchor(&j("bottom")), [0.5, 0.0]);
        assert_eq!(we_alignment_anchor(&j("top")), [0.5, 1.0]);
        assert_eq!(we_alignment_anchor(&j("left")), [0.0, 0.5]);
        assert_eq!(we_alignment_anchor(&j("topright")), [1.0, 1.0]);
        assert_eq!(we_alignment_anchor(&serde_json::Value::Null), [0.5, 0.5]);
    }

    #[test]
    fn test_we_transform_identity() {
        // No origin → defaults to canvas centre → Mural [0.5, 0.5]
        let t = we_transform_to_mural(
            &serde_json::Value::Null,
            &serde_json::Value::Null,
            &serde_json::Value::Null,
            1920.0,
            1080.0,
        );
        assert!((t.origin[0] - 0.5).abs() < 1e-9);
        assert!((t.origin[1] - 0.5).abs() < 1e-9);
        assert!((t.scale[0] - 1.0).abs() < 1e-9);
        assert_eq!(t.rotation, 0.0);
    }

    #[test]
    fn test_we_transform_string_origin() {
        // WE top-left pixel coords: centre of 1920×1080 canvas = "960 540 0"
        let t = we_transform_to_mural(
            &serde_json::json!("960.0 540.0 0.0"),
            &serde_json::Value::Null,
            &serde_json::Value::Null,
            1920.0,
            1080.0,
        );
        // nx = 960/1920 = 0.5, ny = 1 - 540/1080 = 0.5
        assert!((t.origin[0] - 0.5).abs() < 1e-9);
        assert!((t.origin[1] - 0.5).abs() < 1e-9);
    }

    #[test]
    fn test_we_transform_offset() {
        // Object at x=480, y=0 (bottom edge) on 1920×1080 canvas
        let t = we_transform_to_mural(
            &serde_json::json!("480.0 0.0 0.0"),
            &serde_json::Value::Null,
            &serde_json::Value::Null,
            1920.0,
            1080.0,
        );
        // nx = 480/1920 = 0.25, ny = 0/1080 = 0.0 (bottom of the Mural canvas)
        assert!((t.origin[0] - 0.25).abs() < 1e-9);
        assert!(t.origin[1].abs() < 1e-9);
    }

    #[test]
    fn test_we_transform_rotation_flip() {
        let t = we_transform_to_mural(
            &serde_json::Value::Null,
            &serde_json::Value::Null,
            &serde_json::json!("0.0 0.0 0.78539816"),
            1920.0,
            1080.0,
        );
        // WE Z angle is radians: π/4 → 45° (same direction)
        assert!((t.rotation - 45.0).abs() < 1e-6);
    }

    #[test]
    fn parses_wrapped_per_axis_values() {
        assert_eq!(
            parse_we_vec2(&serde_json::json!("1.5 -2")),
            Some([1.5, -2.0])
        );
        assert_eq!(
            parse_we_vec2(&serde_json::json!({"value": [3, 4]})),
            Some([3.0, 4.0])
        );
        assert_eq!(
            parse_we_vec2(&serde_json::json!({"value": {"value": "2"}})),
            Some([2.0, 2.0])
        );
        assert_eq!(parse_we_vec2(&serde_json::Value::Null), None);
    }

    #[test]
    fn negative_scale_mirrors_instead_of_collapsing() {
        let t = we_transform_to_mural(
            &serde_json::json!("960 540 0"),
            &serde_json::json!("-4 3 1"),
            &serde_json::Value::Null,
            1920.0,
            1080.0,
        );
        assert_eq!(t.scale, [-4.0, 3.0]);
        let t = we_transform_to_mural(
            &serde_json::json!("960 540 0"),
            &serde_json::json!("0 -0.00001 1"),
            &serde_json::Value::Null,
            1920.0,
            1080.0,
        );
        assert_eq!(t.scale, [0.0001, -0.0001]);
    }

    #[test]
    fn sized_transform_scales_relative_to_canvas() {
        let v = |s: &str| serde_json::Value::String(s.into());
        let t = we_sized_transform(
            &v("960 540 0"),
            &v("2 1 1"),
            &serde_json::Value::Null,
            &v("4.0 4.0"),
            1920.0,
            1080.0,
        )
        .unwrap();
        assert!(
            (t.scale[0] - 8.0 / 1920.0).abs() < 1e-12 && (t.scale[1] - 4.0 / 1080.0).abs() < 1e-12
        );
        let full = we_sized_transform(
            &v("960 540 0"),
            &v("1 1 1"),
            &serde_json::Value::Null,
            &v("1920 1080"),
            1920.0,
            1080.0,
        )
        .unwrap();
        assert!((full.scale[0] - 1.0).abs() < 1e-12 && (full.scale[1] - 1.0).abs() < 1e-12);
        assert!(parse_we_size(&serde_json::Value::Null).is_none());
    }

    #[test]
    fn object_form_transforms_use_their_value() {
        let animated = serde_json::json!({
            "animation": {"options": {"fps": 10, "length": 60, "mode": "single"}, "relative": true},
            "value": "1920.00000 3840.00000 0.00000"
        });
        assert_eq!(parse_we_vec3(&animated), Some([1920.0, 3840.0, 0.0]));
        let bound = serde_json::json!({"user": "size", "value": "1.5 1.5 1"});
        assert_eq!(parse_we_vec3(&bound), Some([1.5, 1.5, 1.0]));
        assert_eq!(parse_we_vec3(&serde_json::json!({"script": "x"})), None);
        let t = we_transform_to_mural(&animated, &bound, &serde_json::Value::Null, 3840.0, 2160.0);
        assert!((t.origin[1] - 3840.0 / 2160.0).abs() < 1e-9);
        assert_eq!(t.scale, [1.5, 1.5]);
    }
}
