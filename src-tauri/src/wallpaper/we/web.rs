//! WE web wallpaper conversion.

use std::collections::HashMap;
use std::path::Path;

use anyhow::{Context, Result};

use super::helpers::{copy_preview, create_conversion_dir, write_manifest};
use super::properties::convert_properties;
use super::types::{ConversionResult, WeProject};
use crate::wallpaper::manifest::{MuralManifest, VideoFit, WallpaperType};

pub fn convert_web(we_dir: &Path, project: &WeProject) -> Result<ConversionResult> {
    let mut warnings = Vec::new();
    let title = project.title.as_deref().unwrap_or("Converted Wallpaper");
    let dest = create_conversion_dir(title)?;

    // Entry file (usually index.html)
    let entry_file = project.file.as_deref().unwrap_or("index.html");
    let entry_name = Path::new(entry_file)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "index.html".to_string());

    // Copy entire directory tree, excluding project.json and *.pkg
    let skip_names = ["project.json"];
    for entry in walkdir::WalkDir::new(we_dir)
        .min_depth(1)
        .into_iter()
        .filter_map(|e| e.ok())
    {
        let src_path = entry.path();
        let rel = src_path.strip_prefix(we_dir).unwrap_or(src_path);

        // Skip project.json and .pkg files
        if let Some(name) = src_path.file_name().and_then(|n| n.to_str()) {
            if skip_names.contains(&name) {
                continue;
            }
            if name.ends_with(".pkg") {
                continue;
            }
        }

        let dest_path = dest.join(rel);
        if src_path.is_dir() {
            std::fs::create_dir_all(&dest_path)
                .with_context(|| format!("Failed to create directory '{}'", dest_path.display()))?;
        } else if src_path.is_file() {
            if let Some(parent) = dest_path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::copy(src_path, &dest_path)
                .with_context(|| format!("Failed to copy '{}'", src_path.display()))?;
        }
    }

    // Map WE properties to Mural properties
    let properties = convert_properties(project, &mut warnings);
    let preview_name = copy_preview(project, we_dir, &dest);

    let manifest = MuralManifest {
        version: "1".to_string(),
        wallpaper_type: WallpaperType::Web,
        title: title.to_string(),
        description: project.description.clone().unwrap_or_default(),
        author: String::new(),
        tags: project.tags.clone().unwrap_or_default(),
        entry: entry_name,
        preview: preview_name,
        audio: project
            .general
            .as_ref()
            .is_some_and(|g| g.supports_audio_processing),
        audio_gain: None,
        scene_size: None,
        legacy_bloom: None,
        camera_shake: None,
        camera_zoom: None,
        camera_path: None,
        hdr: false,
        media: false,
        disable_dmabuf: false,
        script_layers: Vec::new(),
        user_properties: Default::default(),
        properties,
        loop_video: true,
        fit: VideoFit::Cover,
        muted: false,
        layers: Vec::new(),
        groups: Vec::new(),
        property_groups: Vec::new(),
        buffers: vec![],
        source: None,
    };
    write_manifest(&dest, &manifest)?;

    Ok(ConversionResult {
        path: dest.to_string_lossy().into_owned(),
        warnings,
    })
}
