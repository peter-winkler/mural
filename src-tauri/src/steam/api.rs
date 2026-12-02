use anyhow::{Context, Result};
use keyring::Entry;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::RwLock;

const STEAM_API_BASE: &str = "https://api.steampowered.com";
const KEYRING_SERVICE: &str = "mural";
const KEYRING_API_KEY: &str = "steam-api-key";

/// Store the Steam API key in the system keyring
pub fn store_api_key(api_key: &str) -> Result<()> {
    let entry = Entry::new(KEYRING_SERVICE, KEYRING_API_KEY)?;
    entry.set_password(api_key)?;
    log::info!("Steam API key stored in keyring");
    Ok(())
}

/// Retrieve the Steam API key from the system keyring
pub fn get_api_key_from_keyring() -> Option<String> {
    let entry = Entry::new(KEYRING_SERVICE, KEYRING_API_KEY).ok()?;
    entry.get_password().ok()
}

/// Delete the Steam API key from the system keyring
pub fn delete_api_key() -> Result<()> {
    let entry = Entry::new(KEYRING_SERVICE, KEYRING_API_KEY)?;
    entry.delete_password()?;
    log::info!("Steam API key deleted from keyring");
    Ok(())
}

/// Check if a Steam API key is stored
pub fn has_api_key() -> bool {
    get_api_key_from_keyring().is_some()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkshopItem {
    pub publishedfileid: String,
    pub title: String,
    #[serde(default)]
    pub description: Option<String>,
    pub creator: String,
    #[serde(default, deserialize_with = "deserialize_number_from_string")]
    pub file_size: u64,
    #[serde(default)]
    pub preview_url: String,
    #[serde(default)]
    pub time_created: i64,
    #[serde(default)]
    pub time_updated: i64,
    #[serde(default)]
    pub subscriptions: u32,
    #[serde(default)]
    pub favorited: u32,
    #[serde(default)]
    pub views: u32,
    #[serde(default)]
    pub tags: Vec<WorkshopTag>,
    #[serde(default)]
    pub vote_data: Option<VoteData>,
}

fn deserialize_number_from_string<'de, D>(deserializer: D) -> Result<u64, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::{Error, Unexpected};

    // Steam sends this as a string from some endpoints and a number from others.
    match serde_json::Value::deserialize(deserializer)? {
        serde_json::Value::Number(n) => n
            .as_u64()
            .ok_or_else(|| Error::custom("file_size is not an unsigned integer")),
        serde_json::Value::String(s) => s
            .parse::<u64>()
            .map_err(|_| Error::invalid_value(Unexpected::Str(&s), &"a number string")),
        _ => Ok(0),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkshopTag {
    pub tag: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VoteData {
    pub score: f32,
    pub votes_up: u32,
    pub votes_down: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SteamPlayer {
    pub steamid: String,
    pub personaname: String,
    #[serde(default)]
    pub avatarfull: Option<String>,
}

pub struct WorkshopClient {
    pub(crate) client: Client,
    api_key: Arc<RwLock<Option<String>>>,
    /// Wallpaper Engine's Discover feed, cached.
    pub(crate) explore: super::query::ExploreCache,
}

impl WorkshopClient {
    pub fn new(api_key: Option<String>) -> Self {
        Self {
            client: Client::new(),
            api_key: Arc::new(RwLock::new(api_key)),
            explore: Default::default(),
        }
    }

    /// Update the API key at runtime
    pub async fn set_api_key(&self, api_key: Option<String>) {
        let mut key = self.api_key.write().await;
        *key = api_key;
        log::info!("Workshop client API key updated");
    }

    /// Get a clone of the current API key
    pub(crate) async fn get_api_key(&self) -> Option<String> {
        self.api_key.read().await.clone()
    }

    /// Get detailed information for specific workshop items
    pub async fn get_item_details(&self, workshop_ids: &[String]) -> Result<Vec<WorkshopItem>> {
        let url = format!(
            "{}/ISteamRemoteStorage/GetPublishedFileDetails/v1/",
            STEAM_API_BASE
        );

        let mut form_data = HashMap::new();
        form_data.insert("itemcount".to_string(), workshop_ids.len().to_string());

        for (i, id) in workshop_ids.iter().enumerate() {
            form_data.insert(format!("publishedfileids[{}]", i), id.clone());
        }

        let response = self
            .client
            .post(&url)
            .form(&form_data)
            .send()
            .await
            .context("Failed to send details request")?;

        let json: serde_json::Value = response
            .json()
            .await
            .context("Failed to parse details response")?;

        let items = json["response"]["publishedfiledetails"]
            .as_array()
            .context("Invalid response format")?
            .iter()
            .filter_map(|item| serde_json::from_value(item.clone()).ok())
            .collect();

        Ok(items)
    }

    /// Download preview image for a workshop item
    pub async fn download_preview_image(&self, preview_url: &str) -> Result<Vec<u8>> {
        let response = self
            .client
            .get(preview_url)
            .send()
            .await
            .context("Failed to download preview image")?;

        let bytes = response
            .bytes()
            .await
            .context("Failed to read preview image bytes")?;

        Ok(bytes.to_vec())
    }

    /// Get Steam user display names for a list of Steam IDs
    pub async fn get_player_summaries(
        &self,
        steam_ids: &[String],
    ) -> Result<HashMap<String, String>> {
        if steam_ids.is_empty() {
            return Ok(HashMap::new());
        }

        // API key is required for GetPlayerSummaries
        let api_key = self
            .get_api_key()
            .await
            .context("Steam API key required for GetPlayerSummaries")?;

        let url = format!("{}/ISteamUser/GetPlayerSummaries/v0002/", STEAM_API_BASE);

        // Steam API supports up to 100 IDs per request
        let mut all_players = HashMap::new();

        for chunk in steam_ids.chunks(100) {
            let steamids = chunk.join(",");

            let response = self
                .client
                .get(&url)
                .query(&[("key", api_key.as_str()), ("steamids", &steamids)])
                .send()
                .await
                .context("Failed to send player summaries request")?;

            let json: serde_json::Value = response
                .json()
                .await
                .context("Failed to parse player summaries response")?;

            if let Some(players) = json["response"]["players"].as_array() {
                for player in players {
                    if let Ok(steam_player) = serde_json::from_value::<SteamPlayer>(player.clone())
                    {
                        all_players.insert(steam_player.steamid, steam_player.personaname);
                    }
                }
            }
        }

        Ok(all_players)
    }

    /// Unsubscribe from a Steam Workshop item
    /// Requires Steam API key
    pub async fn unsubscribe_from_workshop(&self, workshop_id: &str) -> Result<()> {
        let api_key = self
            .get_api_key()
            .await
            .context("Steam API key required to unsubscribe from Workshop items")?;

        let url = format!("{}/IPublishedFileService/Unsubscribe/v1/", STEAM_API_BASE);

        let mut form_data = HashMap::new();
        form_data.insert("key", api_key.as_str());
        form_data.insert("publishedfileid", workshop_id);
        form_data.insert("list_type", "1"); // 1 = favorite/subscription list
        form_data.insert("notify_client", "1");

        log::info!("Unsubscribing from workshop item: {}", workshop_id);

        let response = self
            .client
            .post(&url)
            .form(&form_data)
            .send()
            .await
            .context("Failed to send unsubscribe request")?;

        let status = response.status();
        let json: serde_json::Value = response
            .json()
            .await
            .context("Failed to parse unsubscribe response")?;

        log::debug!("Unsubscribe response: status={}, body={}", status, json);

        if !status.is_success() {
            anyhow::bail!("Unsubscribe failed with status {}: {}", status, json);
        }

        log::info!(
            "Successfully unsubscribed from workshop item: {}",
            workshop_id
        );
        Ok(())
    }

    /// Enrich workshop items with creator display names
    pub async fn enrich_with_creator_names(
        &self,
        mut items: Vec<WorkshopItem>,
    ) -> Result<Vec<WorkshopItem>> {
        // Extract unique creator IDs
        let creator_ids: Vec<String> = items
            .iter()
            .map(|item| item.creator.clone())
            .collect::<std::collections::HashSet<_>>()
            .into_iter()
            .collect();

        // Fetch player summaries
        match self.get_player_summaries(&creator_ids).await {
            Ok(player_names) => {
                // Replace creator IDs with display names
                for item in &mut items {
                    if let Some(display_name) = player_names.get(&item.creator) {
                        item.creator = display_name.clone();
                    }
                    // If lookup fails, keep the Steam ID (better than nothing)
                }
                Ok(items)
            }
            Err(e) => {
                // Log error but don't fail - return items with Steam IDs
                log::warn!("Failed to fetch creator names: {}", e);
                Ok(items)
            }
        }
    }
}
