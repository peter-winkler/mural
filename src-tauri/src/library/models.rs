use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize, Serializer};

// Custom serializer to convert tags JSON string to Vec<String> for frontend
fn serialize_tags<S>(tags_json: &String, serializer: S) -> Result<S::Ok, S::Error>
where
    S: Serializer,
{
    let tags: Vec<String> = serde_json::from_str(tags_json).unwrap_or_default();
    tags.serialize(serializer)
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct Wallpaper {
    pub id: i64,
    pub workshop_id: String,
    pub title: String,
    pub description: String,
    pub author: String,
    pub file_path: String,
    pub preview_path: Option<String>,
    pub downloaded_at: DateTime<Utc>,
    #[serde(rename = "last_used_at")]
    pub last_used: Option<DateTime<Utc>>,
    #[serde(rename = "is_favorite")]
    pub favorite: bool,
    #[serde(rename = "tags", serialize_with = "serialize_tags")]
    #[sqlx(rename = "tags")]
    pub tags: String, // JSON array in DB, but serialized as Vec<String> to frontend
    /// Origin of this wallpaper: "steam_workshop", "mural_created", or "mural_store".
    #[serde(default = "default_source")]
    pub source: String,
    /// Mural format version for native wallpapers; None for Steam Workshop entries.
    pub mural_version: Option<String>,
    /// The native (converted) version of a Workshop wallpaper, if one exists:
    /// the Mural wallpaper directory whose manifest names this workshop_id.
    /// Not stored; filled in when the library is listed.
    #[sqlx(skip)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_path: Option<String>,
    /// `None` is automatic (native unless the conversion was rated major),
    /// else "native" or "wallpaper_engine".
    #[serde(default)]
    pub preferred_engine: Option<String>,
    /// The fidelity verdict of the native version, when it has one.
    #[sqlx(skip)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_fidelity: Option<crate::wallpaper::we::fidelity::Fidelity>,
}

/// Fill in `native_path` from the converted wallpapers on disk. Blocking
/// (reads the conversions' manifests); call it off the async runtime.
pub fn attach_native_paths(wallpapers: &mut [Wallpaper]) {
    let Ok(base) = crate::wallpaper::we::helpers::conversion_base_dir() else {
        return;
    };
    let conversions = conversions_by_workshop_id_cached(&base);
    for w in wallpapers.iter_mut() {
        let native = conversions.get(&w.workshop_id);
        w.native_path = native.map(|c| c.dir.to_string_lossy().into_owned());
        w.native_fidelity = native.and_then(|c| c.fidelity.clone());
    }
}

/// A conversion directory as its `mural.json` described it.
#[derive(Clone)]
struct ConversionManifest {
    /// Size and modification time of `mural.json` when it was read.
    stamp: (u64, std::time::SystemTime),
    workshop_id: Option<String>,
    fidelity: Option<crate::wallpaper::we::fidelity::Fidelity>,
}

struct NativeVersion {
    dir: std::path::PathBuf,
    fidelity: Option<crate::wallpaper::we::fidelity::Fidelity>,
}

/// Conversion manifests by directory, re-read only when `mural.json` changes.
static CONVERSION_MANIFESTS: once_cell::sync::Lazy<
    std::sync::Mutex<std::collections::HashMap<std::path::PathBuf, ConversionManifest>>,
> = once_cell::sync::Lazy::new(Default::default);

/// Same answer as `we::conversions_by_workshop_id` plus each conversion's
/// fidelity, without parsing every manifest on every Library listing.
fn conversions_by_workshop_id_cached(
    base: &std::path::Path,
) -> std::collections::HashMap<String, NativeVersion> {
    let mut found = std::collections::HashMap::new();
    let Ok(entries) = std::fs::read_dir(base) else {
        return found;
    };
    let mut cache = CONVERSION_MANIFESTS
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let mut present = std::collections::HashSet::new();
    for entry in entries.flatten() {
        let dir = entry.path();
        let Ok(meta) = std::fs::metadata(dir.join("mural.json")) else {
            continue;
        };
        let Ok(modified) = meta.modified() else {
            continue;
        };
        let stamp = (meta.len(), modified);
        let manifest = match cache.get(&dir) {
            Some(m) if m.stamp == stamp => m.clone(),
            _ => {
                let source = crate::wallpaper::manifest::MuralManifest::load(&dir)
                    .ok()
                    .and_then(|m| m.source);
                let m = ConversionManifest {
                    stamp,
                    workshop_id: source.as_ref().and_then(|s| s.workshop_id.clone()),
                    fidelity: source.and_then(|s| s.fidelity),
                };
                cache.insert(dir.clone(), m.clone());
                m
            }
        };
        present.insert(dir.clone());
        if let Some(id) = manifest.workshop_id {
            found.insert(
                id,
                NativeVersion {
                    dir,
                    fidelity: manifest.fidelity,
                },
            );
        }
    }
    cache.retain(|dir, _| present.contains(dir));
    found
}

fn default_source() -> String {
    "steam_workshop".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct Collection {
    pub id: i64,
    pub name: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewWallpaper {
    pub workshop_id: String,
    pub title: String,
    pub description: String,
    pub author: String,
    pub file_path: String,
    pub preview_path: Option<String>,
    pub tags: Vec<String>,
    /// "steam_workshop" | "mural_created" | "mural_store"
    #[serde(default = "default_source")]
    pub source: String,
    pub mural_version: Option<String>,
}

/// Sort order for library wallpapers
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LibrarySortBy {
    #[default]
    RecentlyAdded,
    RecentlyUsed,
    Title,
    Author,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WallpaperFilter {
    pub query: Option<String>,
    #[serde(default)]
    pub favorite_only: bool,
    #[serde(default)]
    pub tags: Vec<String>,
    pub collection_id: Option<i64>,
    #[serde(default)]
    pub sort_by: LibrarySortBy,
    /// If set, only return wallpapers from this source.
    /// Values: "steam_workshop", "mural_created", "mural_store"
    pub source: Option<String>,
}

impl Default for WallpaperFilter {
    fn default() -> Self {
        Self {
            query: None,
            favorite_only: false,
            tags: Vec::new(),
            collection_id: None,
            sort_by: LibrarySortBy::default(),
            source: None,
        }
    }
}

#[cfg(test)]
mod conversion_cache_tests {
    use super::*;

    fn write_conversion(dir: &std::path::Path, workshop_id: &str) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(
            dir.join("mural.json"),
            format!(
                r#"{{"version":"1","type":"web","title":"s","entry":"index.html",
                   "source":{{"kind":"steam_workshop","workshop_id":"{workshop_id}","original_path":"/w","converted_at":"t","converter":"0"}}}}"#
            ),
        )
        .unwrap();
    }

    #[test]
    fn cached_conversions_follow_manifest_changes() {
        let base = std::env::temp_dir().join(format!("mural-conv-cache-{}", std::process::id()));
        let conv = base.join("scene");
        write_conversion(&conv, "111");
        let found = conversions_by_workshop_id_cached(&base);
        assert_eq!(found.get("111").map(|c| c.dir.clone()), Some(conv.clone()));

        // A rewritten manifest (different size) is read again.
        write_conversion(&conv, "22222");
        let found = conversions_by_workshop_id_cached(&base);
        assert!(!found.contains_key("111"));
        assert!(found.contains_key("22222"));

        // A removed conversion is forgotten.
        std::fs::remove_dir_all(&conv).unwrap();
        assert!(conversions_by_workshop_id_cached(&base).is_empty());
        assert!(!CONVERSION_MANIFESTS.lock().unwrap().contains_key(&conv));
        std::fs::remove_dir_all(&base).unwrap();
    }
}
