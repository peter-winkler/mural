//! WE coordinate system → Mural normalised transform conversion.

use crate::wallpaper::manifest::LayerTransform;

/// Parse a WE vec3 value, which may be a space-separated string `"x y z"` or a
/// JSON array `[x, y, z]`.  Returns `None` if the value is absent or unparseable.
pub fn parse_we_vec3(v: &serde_json::Value) -> Option<[f64; 3]> {
    if let Some(s) = v.as_str() {
        let parts: Vec<f64> = s.split_whitespace()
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
/// WE coordinate system: origin at TOP-LEFT (0,0), Y increases downward.
/// `origin` values are absolute pixel positions on the canvas (e.g. the centre
/// of a 1920×1080 canvas is "960.0 540.0 0.0").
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
    let [_, _, rz]  = parse_we_vec3(angles).unwrap_or([0.0, 0.0, 0.0]);

    // Normalise pixel position to [0,1] and flip Y (WE top-left → Mural bottom-left).
    let nx = ox / canvas_w;
    let ny = 1.0 - (oy / canvas_h);

    // WE Z-angle: positive = counter-clockwise. Mural: positive = clockwise.
    LayerTransform {
        origin:   [nx, ny],
        scale:    [sx.max(0.0001), sy.max(0.0001)],
        rotation: -rz,
        anchor:   [0.5, 0.5],
    }
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_we_transform_identity() {
        // No origin → defaults to canvas centre → Mural [0.5, 0.5]
        let t = we_transform_to_mural(
            &serde_json::Value::Null,
            &serde_json::Value::Null,
            &serde_json::Value::Null,
            1920.0, 1080.0,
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
            1920.0, 1080.0,
        );
        // nx = 960/1920 = 0.5, ny = 1 - 540/1080 = 0.5
        assert!((t.origin[0] - 0.5).abs() < 1e-9);
        assert!((t.origin[1] - 0.5).abs() < 1e-9);
    }

    #[test]
    fn test_we_transform_offset() {
        // Object at x=480, y=0 (top-left area) on 1920×1080 canvas
        let t = we_transform_to_mural(
            &serde_json::json!("480.0 0.0 0.0"),
            &serde_json::Value::Null,
            &serde_json::Value::Null,
            1920.0, 1080.0,
        );
        // nx = 480/1920 = 0.25, ny = 1 - 0/1080 = 1.0 (top of Mural canvas)
        assert!((t.origin[0] - 0.25).abs() < 1e-9);
        assert!((t.origin[1] - 1.0).abs() < 1e-9);
    }

    #[test]
    fn test_we_transform_rotation_flip() {
        let t = we_transform_to_mural(
            &serde_json::Value::Null,
            &serde_json::Value::Null,
            &serde_json::json!("0.0 0.0 45.0"),
            1920.0, 1080.0,
        );
        // WE Z-angle +45° → Mural -45° (sign flip)
        assert!((t.rotation - (-45.0)).abs() < 1e-9);
    }
}
