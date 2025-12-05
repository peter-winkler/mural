use anyhow::{Context, Result};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::process::Command;

/// Represents the colors extracted from a GTK theme
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GtkThemeColors {
    /// Theme name from gsettings
    pub theme_name: String,
    /// Background color (from .background)
    pub background: String,
    /// Secondary background (from textview border or similar)
    pub background_secondary: String,
    /// Surface color (slightly elevated from background)
    pub surface: String,
    /// Surface hover state
    pub surface_hover: String,
    /// Border color
    pub border: String,
    /// Primary text color
    pub foreground: String,
    /// Secondary/dimmed text color
    pub foreground_secondary: String,
    /// Muted text color
    pub foreground_muted: String,
    /// Accent color
    pub accent: String,
    /// Success color (green)
    pub success: String,
    /// Warning color (yellow)
    pub warning: String,
    /// Error color (red)
    pub error: String,
}

impl Default for GtkThemeColors {
    fn default() -> Self {
        // Catppuccin Frappé as fallback
        Self {
            theme_name: "default".to_string(),
            background: "#303446".to_string(),
            background_secondary: "#292c3c".to_string(),
            surface: "#414559".to_string(),
            surface_hover: "#51576d".to_string(),
            border: "#51576d".to_string(),
            foreground: "#c6d0f5".to_string(),
            foreground_secondary: "#b5bfe2".to_string(),
            foreground_muted: "#a5adce".to_string(),
            accent: "#ca9ee6".to_string(),
            success: "#a6d189".to_string(),
            warning: "#e5c890".to_string(),
            error: "#e78284".to_string(),
        }
    }
}

/// Get the current GTK theme name from gsettings
pub fn get_gtk_theme_name() -> Result<String> {
    let output = Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "gtk-theme"])
        .output()
        .context("Failed to execute gsettings")?;

    if !output.status.success() {
        anyhow::bail!("gsettings command failed");
    }

    let theme = String::from_utf8_lossy(&output.stdout)
        .trim()
        .trim_matches('\'')
        .to_string();

    Ok(theme)
}

/// Find the GTK 4.0 CSS file for a theme
fn find_theme_css_path(theme_name: &str) -> Option<PathBuf> {
    let home = dirs::home_dir()?;

    // Try various theme locations
    let locations = vec![
        // User themes
        home.join(".themes").join(theme_name).join("gtk-4.0/gtk.css"),
        home.join(".themes").join(theme_name).join("gtk-4.0/gtk-dark.css"),
        // Linked from ~/.config/gtk-4.0/
        home.join(".config/gtk-4.0/gtk.css"),
        home.join(".config/gtk-4.0/gtk-dark.css"),
        // System themes
        PathBuf::from("/usr/share/themes").join(theme_name).join("gtk-4.0/gtk.css"),
        PathBuf::from("/usr/share/themes").join(theme_name).join("gtk-4.0/gtk-dark.css"),
        // Flatpak themes
        home.join(".local/share/themes").join(theme_name).join("gtk-4.0/gtk.css"),
    ];

    // Also try with variations like removing -dark or similar suffixes
    let theme_variations = vec![
        theme_name.to_string(),
        theme_name.replace("-standard+default", ""),
        theme_name.replace("+default", ""),
        format!("{}-Dark", theme_name.split('-').next().unwrap_or(theme_name)),
    ];

    for variation in &theme_variations {
        for base in &[
            home.join(".themes"),
            PathBuf::from("/usr/share/themes"),
            home.join(".local/share/themes"),
        ] {
            let path = base.join(variation).join("gtk-4.0/gtk.css");
            if path.exists() {
                log::info!("Found GTK theme CSS at: {:?}", path);
                return Some(path);
            }
            let dark_path = base.join(variation).join("gtk-4.0/gtk-dark.css");
            if dark_path.exists() {
                log::info!("Found GTK theme CSS at: {:?}", dark_path);
                return Some(dark_path);
            }
        }
    }

    // Try the linked config path
    for loc in &locations {
        if loc.exists() {
            // Follow symlink if needed
            if let Ok(resolved) = std::fs::canonicalize(loc) {
                log::info!("Found GTK theme CSS at: {:?}", resolved);
                return Some(resolved);
            }
        }
    }

    None
}

/// Extract a hex color from a CSS property value
fn extract_color(css: &str, pattern: &str) -> Option<String> {
    // Try to find the pattern followed by a hex color
    let re = Regex::new(&format!(r"{}[^#]*#([0-9a-fA-F]{{6}}|[0-9a-fA-F]{{3}})", regex::escape(pattern))).ok()?;

    if let Some(caps) = re.captures(css) {
        if let Some(color) = caps.get(1) {
            let hex = color.as_str();
            return Some(format!("#{}", hex));
        }
    }
    None
}

/// Extract color from a class definition like .accent { color: #xxx; }
fn extract_class_color(css: &str, class_name: &str) -> Option<String> {
    // Pattern like: .accent {\n  color: #ca9ee6;\n}
    let pattern = format!(r"\.{}\s*\{{\s*color:\s*#([0-9a-fA-F]{{6}}|[0-9a-fA-F]{{3}})", regex::escape(class_name));
    let re = Regex::new(&pattern).ok()?;

    if let Some(caps) = re.captures(css) {
        if let Some(color) = caps.get(1) {
            return Some(format!("#{}", color.as_str()));
        }
    }
    None
}

/// Extract background-color from a selector
fn extract_background_color(css: &str, selector: &str) -> Option<String> {
    // Pattern for selector followed by background-color
    let pattern = format!(
        r"{}\s*\{{\s*[^}}]*?background-color:\s*#([0-9a-fA-F]{{6}}|[0-9a-fA-F]{{3}})",
        regex::escape(selector)
    );
    let re = Regex::new(&pattern).ok()?;

    if let Some(caps) = re.captures(css) {
        if let Some(color) = caps.get(1) {
            return Some(format!("#{}", color.as_str()));
        }
    }
    None
}

/// Extract the first background-color from the CSS (usually the base)
fn extract_first_background(css: &str) -> Option<String> {
    let re = Regex::new(r"\.background\s*\{[^}]*background-color:\s*#([0-9a-fA-F]{6}|[0-9a-fA-F]{3})").ok()?;
    if let Some(caps) = re.captures(css) {
        if let Some(color) = caps.get(1) {
            return Some(format!("#{}", color.as_str()));
        }
    }
    None
}

/// Extract text color (eff1f5 pattern from .background or .view)
fn extract_text_color(css: &str) -> Option<String> {
    // Look for color in .background or .view selector
    let re = Regex::new(r"\.background\s*\{[^}]*\bcolor:\s*#([0-9a-fA-F]{6}|[0-9a-fA-F]{3})").ok()?;
    if let Some(caps) = re.captures(css) {
        if let Some(color) = caps.get(1) {
            return Some(format!("#{}", color.as_str()));
        }
    }
    None
}

/// Darken a hex color by a percentage
fn darken_color(hex: &str, percent: f32) -> String {
    let hex = hex.trim_start_matches('#');
    let r = u8::from_str_radix(&hex[0..2], 16).unwrap_or(0);
    let g = u8::from_str_radix(&hex[2..4], 16).unwrap_or(0);
    let b = u8::from_str_radix(&hex[4..6], 16).unwrap_or(0);

    let factor = 1.0 - percent;
    let r = (r as f32 * factor) as u8;
    let g = (g as f32 * factor) as u8;
    let b = (b as f32 * factor) as u8;

    format!("#{:02x}{:02x}{:02x}", r, g, b)
}

/// Lighten a hex color by a percentage
fn lighten_color(hex: &str, percent: f32) -> String {
    let hex = hex.trim_start_matches('#');
    let r = u8::from_str_radix(&hex[0..2], 16).unwrap_or(0);
    let g = u8::from_str_radix(&hex[2..4], 16).unwrap_or(0);
    let b = u8::from_str_radix(&hex[4..6], 16).unwrap_or(0);

    let r = ((255 - r) as f32 * percent + r as f32) as u8;
    let g = ((255 - g) as f32 * percent + g as f32) as u8;
    let b = ((255 - b) as f32 * percent + b as f32) as u8;

    format!("#{:02x}{:02x}{:02x}", r, g, b)
}

/// Dim/reduce alpha of a color
fn dim_color(hex: &str, factor: f32) -> String {
    let hex = hex.trim_start_matches('#');
    let r = u8::from_str_radix(&hex[0..2], 16).unwrap_or(0);
    let g = u8::from_str_radix(&hex[2..4], 16).unwrap_or(0);
    let b = u8::from_str_radix(&hex[4..6], 16).unwrap_or(0);

    // Move towards a mid-gray
    let mid = 128u8;
    let r = ((r as f32 * factor) + (mid as f32 * (1.0 - factor))) as u8;
    let g = ((g as f32 * factor) + (mid as f32 * (1.0 - factor))) as u8;
    let b = ((b as f32 * factor) + (mid as f32 * (1.0 - factor))) as u8;

    format!("#{:02x}{:02x}{:02x}", r, g, b)
}

/// Get GTK theme colors - main entry point
pub fn get_gtk_theme_colors() -> GtkThemeColors {
    let theme_name = get_gtk_theme_name().unwrap_or_else(|_| "unknown".to_string());
    log::info!("Getting colors for GTK theme: {}", theme_name);

    // Try to find and parse the theme CSS
    let css_path = find_theme_css_path(&theme_name);

    if let Some(path) = css_path {
        if let Ok(css) = std::fs::read_to_string(&path) {
            log::info!("Parsing GTK CSS from {:?} ({} bytes)", path, css.len());
            return parse_gtk_css(&css, &theme_name);
        }
    }

    log::warn!("Could not find or read GTK theme CSS, using defaults");
    GtkThemeColors {
        theme_name,
        ..Default::default()
    }
}

/// Parse GTK CSS and extract colors
fn parse_gtk_css(css: &str, theme_name: &str) -> GtkThemeColors {
    let mut colors = GtkThemeColors::default();
    colors.theme_name = theme_name.to_string();

    // Extract base background color
    if let Some(bg) = extract_first_background(css) {
        log::debug!("Found background: {}", bg);
        colors.background = bg.clone();
        // Derive secondary background (slightly darker)
        colors.background_secondary = darken_color(&bg, 0.08);
    }

    // Extract text/foreground color
    if let Some(fg) = extract_text_color(css) {
        log::debug!("Found foreground: {}", fg);
        colors.foreground = fg.clone();
        colors.foreground_secondary = dim_color(&fg, 0.85);
        colors.foreground_muted = dim_color(&fg, 0.7);
    }

    // Extract accent color from .accent class
    if let Some(accent) = extract_class_color(css, "accent") {
        log::debug!("Found accent: {}", accent);
        colors.accent = accent;
    }

    // Extract success color from .success class
    if let Some(success) = extract_class_color(css, "success") {
        log::debug!("Found success: {}", success);
        colors.success = success;
    }

    // Extract warning color from .warning class
    if let Some(warning) = extract_class_color(css, "warning") {
        log::debug!("Found warning: {}", warning);
        colors.warning = warning;
    }

    // Extract error color from .error class
    if let Some(error) = extract_class_color(css, "error") {
        log::debug!("Found error: {}", error);
        colors.error = error;
    }

    // Derive surface colors from background
    colors.surface = lighten_color(&colors.background, 0.08);
    colors.surface_hover = lighten_color(&colors.background, 0.15);
    colors.border = lighten_color(&colors.background, 0.12);

    log::info!("Extracted GTK theme colors: bg={}, fg={}, accent={}",
        colors.background, colors.foreground, colors.accent);

    colors
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_class_color() {
        let css = r#"
.accent {
  color: #ca9ee6;
}
.success {
  color: #a6d189;
}
"#;
        assert_eq!(extract_class_color(css, "accent"), Some("#ca9ee6".to_string()));
        assert_eq!(extract_class_color(css, "success"), Some("#a6d189".to_string()));
    }

    #[test]
    fn test_darken_color() {
        assert_eq!(darken_color("#ffffff", 0.5), "#808080");
        assert_eq!(darken_color("#000000", 0.5), "#000000");
    }

    #[test]
    fn test_lighten_color() {
        assert_eq!(lighten_color("#000000", 0.5), "#808080");
    }
}
