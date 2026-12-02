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

/// Fill in `native_path` from the converted wallpapers on disk.
pub fn attach_native_paths(wallpapers: &mut [Wallpaper]) {
    let Ok(base) = crate::wallpaper::we::helpers::conversion_base_dir() else { return };
    let conversions = crate::wallpaper::we::conversions_by_workshop_id(&base);
    for w in wallpapers.iter_mut() {
        let native = conversions.get(&w.workshop_id);
        w.native_path = native.map(|p| p.to_string_lossy().into_owned());
        w.native_fidelity = native.and_then(|p| crate::wallpaper::we::fidelity::of_conversion(p));
    }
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
