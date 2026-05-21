//! WE blend mode mapping.
//!
//! WE has TWO separate blend mode numbering systems:
//! 1. `colorBlendMode` on scene objects (hardware blend) — table below
//! 2. Shader `BLENDMODE` COMBO (0-32, handled IN-SHADER by ApplyBlending)

use crate::wallpaper::manifest::BlendMode;

/// Convert a WE scene object `colorBlendMode` value to a Mural `BlendMode`.
///
/// WE values differ from the shader BLENDMODE combo values.
pub fn object_blend_mode_to_mural(we_mode: u32) -> BlendMode {
    match we_mode {
        0  => BlendMode::Normal,
        1  => BlendMode::Add,
        2  => BlendMode::Multiply,
        3  => BlendMode::Screen,
        4  => BlendMode::Overlay,
        6  => BlendMode::Lighten,
        7  => BlendMode::ColorDodge,
        8  => BlendMode::ColorBurn,
        9  => BlendMode::HardLight,
        11 => BlendMode::Difference,
        12 => BlendMode::Exclusion,
        13 => BlendMode::Hue,
        16 => BlendMode::Luminosity,
        22 => BlendMode::ColorBurn,   // LinearBurn ≈ ColorBurn
        23 => BlendMode::Add,         // LinearDodge = Add
        25 => BlendMode::Subtract,
        30 => BlendMode::Normal,      // PassThrough
        31 => BlendMode::Normal,      // Translucent
        32 => BlendMode::Normal,      // FullTranslucent
        _  => BlendMode::Normal,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_blend_mode_mapping() {
        assert_eq!(object_blend_mode_to_mural(0),  BlendMode::Normal);
        assert_eq!(object_blend_mode_to_mural(1),  BlendMode::Add);
        assert_eq!(object_blend_mode_to_mural(2),  BlendMode::Multiply);
        assert_eq!(object_blend_mode_to_mural(3),  BlendMode::Screen);
        assert_eq!(object_blend_mode_to_mural(4),  BlendMode::Overlay);
        assert_eq!(object_blend_mode_to_mural(7),  BlendMode::ColorDodge);
        assert_eq!(object_blend_mode_to_mural(25), BlendMode::Subtract);
        assert_eq!(object_blend_mode_to_mural(99), BlendMode::Normal); // unknown → Normal
    }
}
