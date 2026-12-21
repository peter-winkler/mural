//! Library database commands for managing downloaded wallpapers.

use crate::library::{
    Collection, LibraryStats, NewWallpaper, PathMarks, Wallpaper, WallpaperFilter,
};
use crate::AppState;
use directories::BaseDirs;
use std::path::PathBuf;
use tauri::State;

use super::CommandResultExt;

/// Where Library thumbnails downloaded from Steam are cached. A file here is
/// never rewritten with a different picture, so it may be cached for good.
pub fn preview_cache_dir() -> Option<PathBuf> {
    BaseDirs::new().map(|b| b.data_dir().join("mural").join("previews"))
}

/// Widest cached thumbnail. Cards show them at roughly 280-480 CSS px, and the
/// detail dialog larger, so this leaves room for HiDPI and the dialog.
const PREVIEW_MAX_WIDTH: u32 = 960;

/// `bytes` re-encoded at most [`PREVIEW_MAX_WIDTH`] wide, or `None` when the
/// image is already that narrow or is not a PNG or JPEG (animated GIFs are
/// kept as they are). Images with transparency stay PNG; the rest become JPEG.
fn shrink_preview(bytes: &[u8]) -> Option<Vec<u8>> {
    let img = image::load_from_memory(bytes).ok()?;
    if img.width() <= PREVIEW_MAX_WIDTH {
        return None;
    }
    let height = (u64::from(img.height()) * u64::from(PREVIEW_MAX_WIDTH) / u64::from(img.width()))
        .max(1) as u32;
    let small = img.resize_exact(
        PREVIEW_MAX_WIDTH,
        height,
        image::imageops::FilterType::Triangle,
    );
    let mut out = Vec::new();
    if img.color().has_alpha() {
        small
            .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
            .ok()?;
    } else {
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85)
            .encode_image(&small.to_rgb8())
            .ok()?;
    }
    Some(out)
}

/// Shrink thumbnails cached at full size by earlier versions. Reads only the
/// image headers of ones that are already small.
fn shrink_cached_previews(dir: &std::path::Path) -> u32 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut shrunk = 0;
    for path in entries.flatten().map(|e| e.path()) {
        let is_still = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "jpg" | "jpeg" | "png"));
        if !is_still || image::image_dimensions(&path).map_or(true, |(w, _)| w <= PREVIEW_MAX_WIDTH)
        {
            continue;
        }
        let Some(small) = std::fs::read(&path).ok().and_then(|b| shrink_preview(&b)) else {
            continue;
        };
        let tmp = path.with_extension("tmp");
        if std::fs::write(&tmp, &small)
            .and_then(|_| std::fs::rename(&tmp, &path))
            .is_ok()
        {
            shrunk += 1;
        } else {
            let _ = std::fs::remove_file(&tmp);
            log::warn!("Could not shrink cached preview {}", path.display());
        }
    }
    shrunk
}

#[tauri::command]
pub async fn refresh_library_author_names(state: State<'_, AppState>) -> Result<u32, String> {
    log::info!("refresh_library_author_names called");

    let workshop_ids = state
        .db
        .get_all_workshop_ids()
        .await
        .map_cmd_err("Failed to get workshop IDs")?;

    if workshop_ids.is_empty() {
        log::info!("No wallpapers in library to refresh");
        return Ok(0);
    }

    log::info!(
        "Refreshing author names for {} wallpapers",
        workshop_ids.len()
    );

    let details = state
        .steam
        .workshop
        .get_item_details(&workshop_ids)
        .await
        .map_cmd_err("Failed to get workshop details")?;

    let enriched_details = state
        .steam
        .workshop
        .enrich_with_creator_names(details)
        .await
        .map_cmd_err("Failed to enrich creator names")?;

    let mut updated = 0;
    for item in enriched_details {
        match state
            .db
            .update_author(&item.publishedfileid, &item.creator)
            .await
        {
            Ok(_) => {
                log::info!(
                    "Updated author for {} to {}",
                    item.publishedfileid,
                    item.creator
                );
                updated += 1;
            }
            Err(e) => {
                log::error!(
                    "Failed to update author for {}: {}",
                    item.publishedfileid,
                    e
                );
            }
        }
    }

    log::info!("Successfully updated {} author names", updated);
    Ok(updated)
}

#[tauri::command]
pub async fn add_to_library(
    wallpaper: NewWallpaper,
    state: State<'_, AppState>,
) -> Result<i64, String> {
    log::info!(
        "add_to_library called: workshop_id={}",
        wallpaper.workshop_id
    );
    state
        .db
        .add_wallpaper(wallpaper)
        .await
        .map_cmd_err("Failed to add to library")
}

#[tauri::command]
pub async fn get_library_wallpaper(
    id: i64,
    state: State<'_, AppState>,
) -> Result<Option<Wallpaper>, String> {
    state
        .db
        .get_wallpaper(id)
        .await
        .map_cmd_err("Failed to get wallpaper")
}

#[tauri::command]
pub async fn get_library_wallpaper_by_workshop_id(
    workshop_id: String,
    state: State<'_, AppState>,
) -> Result<Option<Wallpaper>, String> {
    state
        .db
        .get_wallpaper_by_workshop_id(&workshop_id)
        .await
        .map_cmd_err("Failed to get wallpaper by workshop ID")
}

#[tauri::command]
pub async fn list_library(
    filter: WallpaperFilter,
    state: State<'_, AppState>,
) -> Result<Vec<Wallpaper>, String> {
    let mut wallpapers = state
        .db
        .list_wallpapers(filter)
        .await
        .map_cmd_err("Failed to list library")?;
    // Reading the conversions' manifests is file I/O; keep it off the async workers.
    tokio::task::spawn_blocking(move || {
        crate::library::models::attach_native_paths(&mut wallpapers);
        wallpapers
    })
    .await
    .map_cmd_err("Failed to find native versions")
}

/// Which directory plays a Workshop wallpaper: its native version, unless
/// there is none or the user chose the Wallpaper Engine original.
pub fn choose_play_path(native: Option<PathBuf>, preferred_engine: Option<&str>, original: String) -> String {
    use crate::wallpaper::we::fidelity;
    let level = native.as_deref().and_then(fidelity::of_conversion).map(|f| f.level);
    match native {
        Some(dir) if fidelity::plays_native(true, preferred_engine, level) => dir.to_string_lossy().into_owned(),
        _ => original,
    }
}

#[tauri::command]
pub async fn resolve_play_path(
    workshop_id: String,
    original_path: String,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let preferred = state
        .db
        .get_wallpaper_by_workshop_id(&workshop_id)
        .await
        .map_cmd_err("Failed to look up wallpaper")?
        .and_then(|w| w.preferred_engine);
    let native = crate::wallpaper::we::helpers::conversion_base_dir()
        .ok()
        .and_then(|base| crate::wallpaper::we::conversions_by_workshop_id(&base).remove(&workshop_id));
    Ok(choose_play_path(native, preferred.as_deref(), original_path))
}

#[tauri::command]
pub async fn set_preferred_engine(
    id: i64,
    engine: Option<String>,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state
        .db
        .set_preferred_engine(id, engine.as_deref())
        .await
        .map_cmd_err("Failed to save engine choice")
}

#[tauri::command]
pub async fn toggle_favorite(id: i64, state: State<'_, AppState>) -> Result<bool, String> {
    log::info!("toggle_favorite called: id={}", id);
    state
        .db
        .toggle_favorite(id)
        .await
        .map_cmd_err("Failed to toggle favorite")
}

#[tauri::command]
pub async fn delete_from_library(id: i64, state: State<'_, AppState>) -> Result<(), String> {
    log::info!("delete_from_library called: id={}", id);
    state
        .db
        .delete_wallpaper(id)
        .await
        .map_cmd_err("Failed to delete wallpaper")
}

#[tauri::command]
pub async fn create_collection(name: String, state: State<'_, AppState>) -> Result<i64, String> {
    log::info!("create_collection called: name={}", name);
    state
        .db
        .create_collection(&name)
        .await
        .map_cmd_err("Failed to create collection")
}

#[tauri::command]
pub async fn list_collections(state: State<'_, AppState>) -> Result<Vec<Collection>, String> {
    state
        .db
        .list_collections()
        .await
        .map_cmd_err("Failed to list collections")
}

#[tauri::command]
pub async fn delete_collection(id: i64, state: State<'_, AppState>) -> Result<(), String> {
    log::info!("delete_collection called: id={}", id);
    state
        .db
        .delete_collection(id)
        .await
        .map_cmd_err("Failed to delete collection")
}

#[tauri::command]
pub async fn add_to_collection(
    collection_id: i64,
    wallpaper_id: i64,
    state: State<'_, AppState>,
) -> Result<(), String> {
    log::info!(
        "add_to_collection called: collection_id={}, wallpaper_id={}",
        collection_id,
        wallpaper_id
    );
    state
        .db
        .add_to_collection(collection_id, wallpaper_id)
        .await
        .map_cmd_err("Failed to add to collection")
}

#[tauri::command]
pub async fn get_library_stats(state: State<'_, AppState>) -> Result<LibraryStats, String> {
    state
        .db
        .get_stats()
        .await
        .map_cmd_err("Failed to get stats")
}

/// Fetch fresh preview images from Steam for all library entries that still
/// have a CDN URL instead of a local file path, and cache them locally.
/// Returns the number of entries updated.
#[tauri::command]
pub async fn refresh_library_previews(state: State<'_, AppState>) -> Result<u32, String> {
    log::info!("refresh_library_previews called");

    if let Some(dir) = preview_cache_dir() {
        match tokio::task::spawn_blocking(move || shrink_cached_previews(&dir)).await {
            Ok(0) => {}
            Ok(n) => log::info!("Shrank {n} cached previews to {PREVIEW_MAX_WIDTH} px wide"),
            Err(e) => log::warn!("Shrinking cached previews failed: {e}"),
        }
    }

    let cdn_ids = state
        .db
        .get_cdn_preview_ids()
        .await
        .map_cmd_err("Failed to get CDN preview IDs")?;

    if cdn_ids.is_empty() {
        log::info!("No CDN previews to refresh");
        return Ok(0);
    }

    log::info!("Refreshing previews for {} entries", cdn_ids.len());

    let cache_dir = preview_cache_dir().ok_or("Failed to determine preview cache dir")?;
    tokio::fs::create_dir_all(&cache_dir)
        .await
        .map_cmd_err("Failed to create preview cache dir")?;

    let mut updated: u32 = 0;

    for chunk in cdn_ids.chunks(50) {
        let details = match state.steam.workshop.get_item_details(chunk).await {
            Ok(d) => d,
            Err(e) => {
                log::warn!("Failed to fetch workshop details for chunk: {}", e);
                continue;
            }
        };

        for item in details {
            if item.preview_url.is_empty() {
                continue;
            }

            let bytes = match state
                .steam
                .workshop
                .download_preview_image(&item.preview_url)
                .await
            {
                Ok(b) => b,
                Err(e) => {
                    log::warn!(
                        "Failed to download preview for {}: {}",
                        item.publishedfileid,
                        e
                    );
                    continue;
                }
            };

            let ext = if item.preview_url.to_lowercase().contains(".gif") {
                "gif"
            } else {
                "jpg"
            };
            let bytes = if ext == "jpg" {
                match tokio::task::spawn_blocking(move || shrink_preview(&bytes).unwrap_or(bytes))
                    .await
                {
                    Ok(b) => b,
                    Err(e) => {
                        log::warn!(
                            "Failed to shrink preview for {}: {}",
                            item.publishedfileid,
                            e
                        );
                        continue;
                    }
                }
            } else {
                bytes
            };
            let local_path = cache_dir.join(format!("{}.{}", item.publishedfileid, ext));

            if let Err(e) = tokio::fs::write(&local_path, &bytes).await {
                log::warn!(
                    "Failed to write preview for {}: {}",
                    item.publishedfileid,
                    e
                );
                continue;
            }

            match state
                .db
                .update_preview_path(&item.publishedfileid, &local_path.to_string_lossy())
                .await
            {
                Ok(_) => {
                    updated += 1;
                    log::debug!("Updated preview for {}", item.publishedfileid);
                }
                Err(e) => {
                    log::warn!(
                        "Failed to update preview path for {}: {}",
                        item.publishedfileid,
                        e
                    );
                }
            }
        }
    }

    log::info!("Successfully refreshed {} previews", updated);
    Ok(updated)
}

#[cfg(test)]
mod play_path_tests {
    use super::*;

    #[test]
    fn native_plays_unless_the_original_was_chosen() {
        let native = || Some(PathBuf::from("/c/cybering"));
        assert_eq!(choose_play_path(native(), None, "/w/1".into()), "/c/cybering");
        assert_eq!(choose_play_path(native(), Some("wallpaper_engine"), "/w/1".into()), "/w/1");
        assert_eq!(choose_play_path(None, None, "/w/1".into()), "/w/1");
    }
}

#[cfg(test)]
mod preview_tests {
    use super::*;

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_pixel(width, height, image::Rgb([10, 120, 200]))
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }

    #[test]
    fn wide_previews_shrink_to_max_width_keeping_aspect() {
        let small = shrink_preview(&png(1920, 1080)).expect("shrunk");
        let img = image::load_from_memory(&small).unwrap();
        assert_eq!((img.width(), img.height()), (960, 540));
        assert_eq!(
            image::guess_format(&small).unwrap(),
            image::ImageFormat::Jpeg
        );
    }

    #[test]
    fn transparent_previews_stay_png() {
        let mut out = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(1920, 1080, image::Rgba([10, 120, 200, 0]))
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        let small = shrink_preview(&out.into_inner()).expect("shrunk");
        assert_eq!(
            image::guess_format(&small).unwrap(),
            image::ImageFormat::Png
        );
        assert!(image::load_from_memory(&small).unwrap().color().has_alpha());
    }

    #[test]
    fn narrow_or_undecodable_previews_are_kept() {
        assert!(shrink_preview(&png(960, 960)).is_none());
        assert!(shrink_preview(b"GIF89a not really").is_none());
    }
}

/// Flip the favourite flag of a wallpaper made in Studio (keyed by path).
#[tauri::command]
pub async fn toggle_path_favorite(path: String, state: State<'_, AppState>) -> Result<bool, String> {
    state
        .db
        .toggle_path_favorite(&path)
        .await
        .map_cmd_err("Failed to toggle favorite")
}

/// Add a wallpaper made in Studio (keyed by path) to a collection.
#[tauri::command]
pub async fn add_path_to_collection(
    collection_id: i64,
    path: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    state
        .db
        .add_path_to_collection(collection_id, &path)
        .await
        .map_cmd_err("Failed to add to collection")
}

/// Favourites and collection membership of wallpapers made in Studio.
#[tauri::command]
pub async fn get_path_marks(state: State<'_, AppState>) -> Result<PathMarks, String> {
    state
        .db
        .path_marks()
        .await
        .map_cmd_err("Failed to load favourites")
}
