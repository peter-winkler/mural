//! WE video wallpaper conversion.

use std::collections::HashMap;
use std::path::Path;

use anyhow::Result;

use super::helpers::{copy_preview, create_conversion_dir, write_manifest};
use super::types::{ConversionResult, WeProject};
use crate::wallpaper::manifest::{MuralManifest, VideoFit, WallpaperType};

pub fn convert_video(we_dir: &Path, project: &WeProject) -> Result<ConversionResult> {
    let mut warnings = Vec::new();
    let title = project.title.as_deref().unwrap_or("Converted Wallpaper");
    let dest = create_conversion_dir(title)?;

    // Copy video file
    let video_file = project.file.as_deref().unwrap_or("video.mp4");
    let src_video = we_dir.join(video_file);
    let entry_name = Path::new(video_file)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "video.mp4".to_string());

    if src_video.exists() {
        std::fs::copy(&src_video, dest.join(&entry_name)).map_err(|e| {
            anyhow::anyhow!("Failed to copy video file '{}': {}", src_video.display(), e)
        })?;
    } else {
        warnings.push(format!(
            "Video file '{}' not found — entry field points to a missing file",
            video_file
        ));
    }

    // Copy preview
    let preview_name = copy_preview(project, we_dir, &dest);

    // Build manifest
    let manifest = MuralManifest {
        version: "1".to_string(),
        wallpaper_type: WallpaperType::Video,
        title: title.to_string(),
        description: project.description.clone().unwrap_or_default(),
        author: String::new(),
        tags: project.tags.clone().unwrap_or_default(),
        entry: entry_name,
        preview: preview_name,
        audio: false,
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
        properties: HashMap::new(),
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
