//! Tauri commands for the Mural Community Store.
//!
//! All network requests go to the MURAL_STORE_URL environment variable
//! (or the hardcoded production URL) so no API key is needed.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

// ── Constants ──────────────────────────────────────────────────────────────

/// Default production store URL. Override with MURAL_STORE_URL env var.
const DEFAULT_STORE_URL: &str = "https://mural-store.workers.dev";

fn store_base_url() -> String {
    std::env::var("MURAL_STORE_URL").unwrap_or_else(|_| DEFAULT_STORE_URL.to_string())
}

// ── Types ──────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoreWallpaper {
    pub id: String,
    pub title: String,
    pub description: String,
    pub author_name: String,
    pub author_id: String,
    #[serde(rename = "type")]
    pub wallpaper_type: String,
    pub entry: String,
    pub tags: Vec<String>,
    pub downloads: u64,
    pub preview_url: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Deserialize)]
#[allow(dead_code)]
struct StoreListResponse {
    wallpapers: Vec<StoreWallpaper>,
    limit: u32,
    offset: u32,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct StoreListParams {
    pub q: Option<String>,
    #[serde(rename = "type")]
    pub wallpaper_type: Option<String>,
    pub sort: Option<String>, // "newest" | "popular"
    pub limit: Option<u32>,
    pub offset: Option<u32>,
}

// ── HTTP helper ────────────────────────────────────────────────────────────

fn http_client() -> reqwest::blocking::Client {
    reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .user_agent("Mural/0.1")
        .build()
        .expect("Failed to build HTTP client")
}

// ── Local install directory ────────────────────────────────────────────────

fn store_install_dir() -> Result<PathBuf> {
    let dir = dirs::data_local_dir()
        .ok_or_else(|| anyhow::anyhow!("Could not determine local data directory"))?
        .join("mural")
        .join("store");
    if !dir.exists() {
        std::fs::create_dir_all(&dir)?;
    }
    Ok(dir)
}

// ── Commands ───────────────────────────────────────────────────────────────

/// List/search community store wallpapers.
#[tauri::command]
pub async fn list_store_wallpapers(params: StoreListParams) -> Result<Vec<StoreWallpaper>, String> {
    let base = store_base_url();
    let mut url = format!("{base}/v1/wallpapers");
    let mut query: Vec<String> = Vec::new();

    if let Some(ref q) = params.q {
        if !q.is_empty() {
            query.push(format!("q={}", urlencoding::encode(q)));
        }
    }
    if let Some(ref t) = params.wallpaper_type {
        query.push(format!("type={}", urlencoding::encode(t)));
    }
    if let Some(ref s) = params.sort {
        query.push(format!("sort={}", urlencoding::encode(s)));
    }
    query.push(format!("limit={}", params.limit.unwrap_or(24)));
    query.push(format!("offset={}", params.offset.unwrap_or(0)));

    if !query.is_empty() {
        url = format!("{}?{}", url, query.join("&"));
    }

    let resp: StoreListResponse = tokio::task::spawn_blocking(move || {
        http_client()
            .get(&url)
            .send()
            .context("Failed to reach store")?
            .json::<StoreListResponse>()
            .context("Failed to parse store response")
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())?;

    Ok(resp.wallpapers)
}

/// Get a single community store wallpaper by ID.
#[tauri::command]
pub async fn get_store_wallpaper(id: String) -> Result<StoreWallpaper, String> {
    let base = store_base_url();
    let url = format!("{base}/v1/wallpapers/{id}");
    tokio::task::spawn_blocking(move || {
        http_client()
            .get(&url)
            .send()
            .context("Failed to reach store")?
            .json::<StoreWallpaper>()
            .context("Failed to parse wallpaper")
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

/// Download and install a wallpaper from the community store.
///
/// Downloads the zip archive, extracts it into the local store directory,
/// and returns the path to the installed wallpaper directory.
#[tauri::command]
pub async fn install_store_wallpaper(id: String) -> Result<String, String> {
    let base = store_base_url();
    let dl_url = format!("{base}/v1/wallpapers/{id}/dl");
    let install_dir = store_install_dir().map_err(|e| e.to_string())?;
    let wallpaper_dir = install_dir.join(&id);

    if wallpaper_dir.exists() {
        // Already installed — return existing path.
        return Ok(wallpaper_dir.to_string_lossy().into_owned());
    }

    let bytes = tokio::task::spawn_blocking(move || {
        http_client()
            .get(&dl_url)
            .send()
            .context("Failed to download from store")?
            .bytes()
            .context("Failed to read response bytes")
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())?;

    // Extract zip archive
    let cursor = std::io::Cursor::new(bytes);
    let mut archive = zip::ZipArchive::new(cursor).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&wallpaper_dir).map_err(|e| e.to_string())?;
    archive
        .extract(&wallpaper_dir)
        .map_err(|e| format!("Failed to extract archive: {e}"))?;

    Ok(wallpaper_dir.to_string_lossy().into_owned())
}

/// Check whether a store wallpaper is already installed locally.
#[tauri::command]
pub async fn is_store_wallpaper_installed(id: String) -> Result<bool, String> {
    let install_dir = store_install_dir().map_err(|e| e.to_string())?;
    Ok(install_dir.join(&id).exists())
}

/// Publish a locally-created wallpaper to the community store.
///
/// Zips the wallpaper directory and uploads it via multipart form-data.
/// Returns the assigned store ID on success.
#[tauri::command]
pub async fn publish_to_store(
    wallpaper_path: String,
    author_name: String,
    author_id: String,
) -> Result<String, String> {
    use crate::wallpaper::MuralManifest;

    let path = PathBuf::from(&wallpaper_path);
    let manifest = MuralManifest::load(&path).map_err(|e| e.to_string())?;

    // Zip the wallpaper directory in memory
    let bytes = tokio::task::spawn_blocking({
        let path = path.clone();
        move || zip_directory(&path)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())?;

    let base = store_base_url();
    let url = format!("{base}/v1/wallpapers");
    let title = manifest.title.clone();
    let description = manifest.description.clone();
    let wtype = match manifest.wallpaper_type {
        crate::wallpaper::manifest::WallpaperType::Shader => "shader",
        crate::wallpaper::manifest::WallpaperType::Web => "web",
        _ => return Err("Only shader and web wallpapers can be published".to_string()),
    };
    let entry = manifest.entry.clone();
    let tags = serde_json::to_string(&manifest.tags).unwrap_or_else(|_| "[]".to_string());

    // Read preview image if present
    let preview_bytes = manifest
        .preview
        .as_ref()
        .and_then(|p| std::fs::read(path.join(p)).ok());
    let preview_name = manifest
        .preview
        .clone()
        .unwrap_or_else(|| "preview.png".to_string());

    #[derive(serde::Deserialize)]
    struct PublishResponse {
        id: String,
    }

    let resp: PublishResponse = tokio::task::spawn_blocking(move || {
        let client = http_client();
        let mut form = reqwest::blocking::multipart::Form::new()
            .text("title", title)
            .text("description", description)
            .text("author_name", author_name)
            .text("author_id", author_id)
            .text("type", wtype)
            .text("entry", entry)
            .text("tags", tags)
            .part(
                "archive",
                reqwest::blocking::multipart::Part::bytes(bytes)
                    .file_name("wallpaper.zip")
                    .mime_str("application/zip")
                    .unwrap(),
            );

        if let Some(preview) = preview_bytes {
            form = form.part(
                "preview",
                reqwest::blocking::multipart::Part::bytes(preview)
                    .file_name(preview_name)
                    .mime_str("image/png")
                    .unwrap(),
            );
        }

        client
            .post(&url)
            .multipart(form)
            .send()
            .context("Failed to upload to store")?
            .json::<PublishResponse>()
            .context("Failed to parse publish response")
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())?;

    Ok(resp.id)
}

// ── Zip helper ─────────────────────────────────────────────────────────────

fn zip_directory(dir: &std::path::Path) -> Result<Vec<u8>> {
    use std::io::Write;
    let mut buf = Vec::new();
    {
        let cursor = std::io::Cursor::new(&mut buf);
        let mut zip = zip::ZipWriter::new(cursor);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);

        let walker = walkdir::WalkDir::new(dir)
            .into_iter()
            .filter_map(|e| e.ok());
        for entry in walker {
            let path = entry.path();
            let name = path.strip_prefix(dir).unwrap_or(path);
            if path.is_file() {
                zip.start_file(name.to_string_lossy(), options)
                    .context("Failed to add file to zip")?;
                let data = std::fs::read(path).context("Failed to read file for zip")?;
                zip.write_all(&data).context("Failed to write to zip")?;
            }
        }
        zip.finish().context("Failed to finalise zip")?;
    }
    Ok(buf)
}
