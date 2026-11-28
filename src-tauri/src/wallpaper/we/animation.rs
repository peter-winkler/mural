//! Wallpaper Engine timeline animations → Mural keyframe tracks.
//!
//! WE stores an animated value as `{"animation": {...}, "value": v}`:
//!
//! ```json
//! {"animation": {"options": {"fps": 15, "length": 225, "mode": "loop", "wraploop": true},
//!                "c0": [{"frame": 0, "value": 0,
//!                        "back":  {"enabled": true, "x": -1, "y": 0},
//!                        "front": {"enabled": true, "x": 1,  "y": 0}}, ...],
//!                "c1": [...], "c2": [...]},
//!  "value": 0.0}
//! ```
//!
//! One `cN` list per component; handle `x` is in frames and `y` in value
//! units, relative to the keyframe. A disabled handle makes its side of the
//! segment straight. The format is undocumented; this follows the files.

use serde_json::Value;

use crate::wallpaper::manifest::{Keyframe, KeyframeHandle, KeyframeTrack, TrackMode};

fn handle(v: Option<&Value>) -> Option<KeyframeHandle> {
    let v = v?;
    if !v.get("enabled").and_then(Value::as_bool).unwrap_or(false) {
        return None;
    }
    let x = v.get("x").and_then(Value::as_f64)?;
    let y = v.get("y").and_then(Value::as_f64).unwrap_or(0.0);
    Some([x, y])
}

/// The keyframe track of an animated WE value, or `None` when the value is
/// not animated (or the animation is unusable: no fps, length or keyframes).
pub fn parse_we_animation(v: &Value) -> Option<KeyframeTrack> {
    let anim = v.get("animation")?;
    let opts = anim.get("options");
    let opt = |k: &str| opts.and_then(|o| o.get(k));
    let fps = opt("fps").and_then(Value::as_f64).filter(|f| *f > 0.0)?;
    let length = opt("length").and_then(Value::as_f64).filter(|l| *l > 0.0)?;
    let mode = match opt("mode").and_then(Value::as_str) {
        Some("single") => TrackMode::Single,
        Some("mirror") => TrackMode::Mirror,
        _ => TrackMode::Loop,
    };
    let wrap = opt("wraploop").and_then(Value::as_bool).unwrap_or(false);

    let mut channels = Vec::new();
    for i in 0.. {
        let Some(keys) = anim.get(format!("c{i}")).and_then(Value::as_array) else {
            break;
        };
        let mut ch: Vec<Keyframe> = keys
            .iter()
            .filter_map(|k| {
                Some(Keyframe {
                    frame: k.get("frame")?.as_f64()?,
                    value: k.get("value")?.as_f64()?,
                    back: handle(k.get("back")),
                    front: handle(k.get("front")),
                })
            })
            .collect();
        if ch.is_empty() {
            return None;
        }
        ch.sort_by(|a, b| a.frame.total_cmp(&b.frame));
        channels.push(ch);
    }
    if channels.is_empty() {
        return None;
    }
    Some(KeyframeTrack {
        fps,
        length,
        mode,
        wrap,
        channels,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_a_looping_scalar_with_handles() {
        let v = json!({"animation": {
            "options": {"fps": 15, "length": 225, "mode": "loop", "wraploop": true},
            "c0": [
                {"frame": 31, "value": 1,
                 "back": {"enabled": false, "x": -1, "y": 0}, "front": {"enabled": false, "x": 1, "y": 0}},
                {"frame": 0, "value": 0,
                 "back": {"enabled": true, "x": -1, "y": 0}, "front": {"enabled": true, "x": 1.5, "y": -0.25}}
            ]}, "value": 0.0});
        let t = parse_we_animation(&v).unwrap();
        assert_eq!(
            (t.fps, t.length, t.mode, t.wrap),
            (15.0, 225.0, TrackMode::Loop, true)
        );
        assert_eq!(t.channels.len(), 1);
        let k = &t.channels[0];
        assert_eq!((k[0].frame, k[0].value), (0.0, 0.0), "sorted by frame");
        assert_eq!(k[0].front, Some([1.5, -0.25]));
        assert_eq!(k[1].front, None, "disabled handle is a straight segment");
    }

    #[test]
    fn parses_colour_channels_and_modes() {
        let key = |v: f64| json!({"frame": 0, "value": v});
        let v = json!({"animation": {"options": {"fps": 2, "length": 60, "mode": "mirror"},
            "c0": [key(1.0)], "c1": [key(0.5)], "c2": [key(0.0)]}, "value": "1 0.5 0"});
        let t = parse_we_animation(&v).unwrap();
        assert_eq!(t.mode, TrackMode::Mirror);
        assert_eq!(t.channels.len(), 3);
        assert_eq!(t.channels[1][0].value, 0.5);
    }

    #[test]
    fn plain_and_broken_values_are_not_animations() {
        assert!(parse_we_animation(&json!(0.5)).is_none());
        assert!(parse_we_animation(&json!({"user": "x", "value": 1})).is_none());
        assert!(parse_we_animation(&json!({"animation": {"options": {"fps": 0, "length": 5}, "c0": [{"frame": 0, "value": 1}]}})).is_none());
        assert!(
            parse_we_animation(&json!({"animation": {"options": {"fps": 5, "length": 5}}}))
                .is_none()
        );
    }
}
