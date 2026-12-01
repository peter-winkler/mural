//! WE blend mode mapping.
//!
//! WE has TWO separate blend mode numbering systems:
//! 1. `colorBlendMode` on scene objects (hardware blend) — table below
//! 2. Shader `BLENDMODE` COMBO (0-32, handled IN-SHADER by ApplyBlending)

use crate::wallpaper::manifest::BlendMode;

/// Convert a WE scene object `colorBlendMode` value to a Mural `BlendMode`.
///
/// WE numbers these like the shader `BLENDMODE` combo in `common_blending.h`
/// (1 = Darken … 7 = Screen, 9 = Add, 31 = Add-by-opacity); CaptSilver's
/// wallpaper-scene-renderer feeds the value straight into that combo. Modes
/// Mural cannot draw fall back to Normal.
pub fn object_blend_mode_to_mural(we_mode: u32) -> BlendMode {
    match we_mode {
        1 | 5 => BlendMode::Darken,
        2 => BlendMode::Multiply,
        3 => BlendMode::ColorBurn,
        4 | 20 => BlendMode::Subtract,
        6 | 10 => BlendMode::Lighten,
        7 => BlendMode::Screen,
        8 => BlendMode::ColorDodge,
        9 | 31 => BlendMode::Add,
        11 => BlendMode::Overlay,
        12 => BlendMode::SoftLight,
        13 => BlendMode::HardLight,
        14 => BlendMode::VividLight,
        15 => BlendMode::LinearLight,
        16 => BlendMode::PinLight,
        18 => BlendMode::Difference,
        19 => BlendMode::Exclusion,
        26 => BlendMode::Hue,
        27 => BlendMode::Saturation,
        28 => BlendMode::Color,
        29 => BlendMode::Luminosity,
        _ => BlendMode::Normal,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_blend_mode_mapping() {
        assert_eq!(object_blend_mode_to_mural(0), BlendMode::Normal);
        assert_eq!(object_blend_mode_to_mural(2), BlendMode::Multiply);
        assert_eq!(object_blend_mode_to_mural(7), BlendMode::Screen);
        assert_eq!(object_blend_mode_to_mural(9), BlendMode::Add);
        assert_eq!(object_blend_mode_to_mural(11), BlendMode::Overlay);
        assert_eq!(object_blend_mode_to_mural(99), BlendMode::Normal); // unknown → Normal
    }
}
