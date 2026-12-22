//! How faithful a conversion is, judged from the converter's own warnings.
//!
//! The converter already says what it skipped or approximated; this turns
//! those lines into a verdict Mural can act on (play the original instead,
//! and say why). Unknown warnings count as minor, so a new kind of warning
//! is never taken as harmless.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FidelityLevel {
    /// Nothing known to be missing or approximated.
    Faithful,
    /// Approximated details: a still animation, a fallback sprite, a smooth shake.
    Minor,
    /// Something visible was dropped: a layer, an effect, a texture or a video.
    Major,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fidelity {
    pub level: FidelityLevel,
    /// The warnings behind the verdict, worst first (informational ones left out).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub problems: Vec<String>,
}

/// Most problems kept in the manifest; the rest are summarised in one line.
const MAX_PROBLEMS: usize = 12;

/// Lines that describe what was done rather than what was lost. The shader
/// translator's notes (uniforms left at defaults, inlined vertex varyings,
/// visibility left at its default) appear in hundreds of corpus wallpapers
/// that match Wallpaper Engine and in none that diverge (we-corpus runs 8-11).
const INFORMATIONAL: &[&str] = &[
    "Remaining g_* uniforms",
    "vertex shader inlined for varyings",
    "Unknown WE varyings found",
    "visibility controlled by property",
    "visibility is controlled by property",
    "group with nothing to draw",
    "particles (lifetime",
    "directional velocity",
    "sprite sheet",
    "auto-converted from",
    "resolved as a layer-local image composite input",
    "unknown WE type",
    "has no 'text' field",
];

/// The verdict saved with a conversion, if it has one.
pub fn of_conversion(dir: &std::path::Path) -> Option<Fidelity> {
    crate::wallpaper::manifest::MuralManifest::load(dir).ok()?.source?.fidelity
}

/// Whether a Workshop wallpaper plays its native version. An explicit choice
/// wins; otherwise a conversion that dropped something (major) falls back to
/// the Wallpaper Engine original.
pub fn plays_native(has_native: bool, preferred_engine: Option<&str>, fidelity: Option<FidelityLevel>) -> bool {
    match preferred_engine {
        Some("native") => has_native,
        Some("wallpaper_engine") => false,
        _ => has_native && fidelity != Some(FidelityLevel::Major),
    }
}

pub fn classify(warning: &str) -> Option<FidelityLevel> {
    let w = warning;
    if INFORMATIONAL.iter().any(|p| w.contains(p)) {
        return None;
    }
    let dropped = w.contains("skipped")
        || w.contains("not found")
        || w.contains("no passes found")
        || w.contains("parse error")
        || w.contains("write failed")
        || w.contains("failed to write");
    let major = (w.starts_with("Object '") && !w.contains("sound object") && dropped)
        || (w.starts_with("Effect '") && dropped)
        || (w.starts_with("Particle '") && dropped)
        || w.starts_with("Texture '")
        || w.starts_with("Video file");
    Some(if major { FidelityLevel::Major } else { FidelityLevel::Minor })
}

pub fn assess(warnings: &[String]) -> Fidelity {
    let mut found: Vec<(FidelityLevel, &String)> = warnings
        .iter()
        .filter_map(|w| classify(w).map(|level| (level, w)))
        .collect();
    found.sort_by(|a, b| b.0.cmp(&a.0));
    let level = found.first().map_or(FidelityLevel::Faithful, |f| f.0);
    let mut problems: Vec<String> = found.iter().take(MAX_PROBLEMS).map(|f| f.1.clone()).collect();
    if found.len() > MAX_PROBLEMS {
        problems.push(format!("…and {} more", found.len() - MAX_PROBLEMS));
    }
    Fidelity { level, problems }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn informational_lines_leave_a_conversion_faithful() {
        let f = assess(&s(&[
            "Particle 'rain': converted 400 particles (lifetime 1.0–2.0s) — JS particle system",
            "Effect 'shake' pass 0: shader auto-converted from 'effects/shake' — review recommended",
            "Particle 'dust': sprite sheet 4×4 grid (16 frames)",
            "Effect 'effects/scroll/effect.json' pass 0 (shaders/effects/scroll.frag): Remaining g_* uniforms (g_Scale) — check if they need manual mapping",
            "Effect 'effects/scroll/effect.json' pass 0 (shaders/effects/scroll.frag): vertex shader inlined for varyings: v_Scroll",
            "Object 'blur': visibility controlled by property 'blur' — using default state; runtime show/hide requires manual wiring",
        ]));
        assert_eq!(f, Fidelity { level: FidelityLevel::Faithful, problems: vec![] });
    }

    #[test]
    fn approximations_are_minor_and_drops_are_major_worst_first() {
        let f = assess(&s(&[
            "Animated texture fire: packed atlas, drawn as its first frame",
            "Effect 'godrays': shader 'effects/godrays' not found in pkg — skipped",
        ]));
        assert_eq!(f.level, FidelityLevel::Major);
        assert!(f.problems[0].starts_with("Effect 'godrays'"));
        assert_eq!(f.problems.len(), 2);

        let minor = assess(&s(&["Camera shake roughness 0.4 is not modelled (measured only at 0); using a smooth shake"]));
        assert_eq!(minor.level, FidelityLevel::Minor);
    }

    #[test]
    fn missing_sound_is_minor_and_unknown_warnings_are_not_ignored() {
        assert_eq!(
            classify("Object 'music': sound object has no extractable audio files — skipped"),
            Some(FidelityLevel::Minor)
        );
        assert_eq!(classify("Something new the converter says"), Some(FidelityLevel::Minor));
        assert_eq!(
            classify("Object 'Light': light source not modelled (it lights only 3D-lit materials), left out"),
            Some(FidelityLevel::Minor)
        );
        assert_eq!(classify("Object 'Rain Effects': group with nothing to draw"), None);
        assert_eq!(
            classify("Particle 'Ember': 2 event-driven child system(s) not converted"),
            Some(FidelityLevel::Minor)
        );
        assert_eq!(
            classify("Object 'Light shafts - linear': unrecognized object type, skipped"),
            Some(FidelityLevel::Major)
        );
        assert_eq!(
            classify("Object 'bg' (12): image not extractable, skipped with its effects"),
            Some(FidelityLevel::Major)
        );
    }

    #[test]
    fn major_falls_back_unless_native_was_chosen() {
        use FidelityLevel::*;
        assert!(plays_native(true, None, Some(Minor)));
        assert!(plays_native(true, None, None)); // older conversion, no verdict
        assert!(!plays_native(true, None, Some(Major)));
        assert!(plays_native(true, Some("native"), Some(Major)));
        assert!(!plays_native(true, Some("wallpaper_engine"), Some(Faithful)));
        assert!(!plays_native(false, Some("native"), None));
    }

    #[test]
    fn long_lists_are_capped_with_a_count() {
        let many: Vec<String> = (0..20).map(|i| format!("Texture 't{i}': not found in pkg or filesystem — skipped")).collect();
        let f = assess(&many);
        assert_eq!(f.problems.len(), MAX_PROBLEMS + 1);
        assert_eq!(f.problems.last().unwrap(), "…and 8 more");
    }
}
