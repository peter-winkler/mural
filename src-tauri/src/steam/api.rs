use anyhow::{Context, Result};
use keyring::Entry;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::RwLock;

const WALLPAPER_ENGINE_APP_ID: u32 = 431960;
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
    #[serde(deserialize_with = "deserialize_number_from_string")]
    pub file_size: u64,
    pub preview_url: String,
    pub time_created: i64,
    pub time_updated: i64,
    pub subscriptions: u32,
    pub favorited: u32,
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

    let s = String::deserialize(deserializer)?;
    s.parse::<u64>()
        .map_err(|_| Error::invalid_value(Unexpected::Str(&s), &"a number string"))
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
pub struct SearchParams {
    pub query: Option<String>,
    pub page: u32,
    pub per_page: u32,
    pub tags: Vec<String>,
    pub sort_by: SortType,
    /// For trend queries: time period in days (1-7). Also affects "most subscribed" queries.
    pub days: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SteamPlayer {
    pub steamid: String,
    pub personaname: String,
    #[serde(default)]
    pub avatarfull: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum SortType {
    RankedByVote,
    RankedByPublicationDate,
    RankedByTrend,
}

impl Default for SearchParams {
    fn default() -> Self {
        Self {
            query: None,
            page: 1,
            per_page: 50,
            tags: Vec::new(),
            sort_by: SortType::RankedByVote,
            days: None,
        }
    }
}

pub struct WorkshopClient {
    client: Client,
    api_key: Arc<RwLock<Option<String>>>,
}

impl WorkshopClient {
    pub fn new(api_key: Option<String>) -> Self {
        Self {
            client: Client::new(),
            api_key: Arc::new(RwLock::new(api_key)),
        }
    }

    /// Update the API key at runtime
    pub async fn set_api_key(&self, api_key: Option<String>) {
        let mut key = self.api_key.write().await;
        *key = api_key;
        log::info!("Workshop client API key updated");
    }

    /// Get a clone of the current API key
    async fn get_api_key(&self) -> Option<String> {
        self.api_key.read().await.clone()
    }

    /// Search for workshop items
    pub async fn search_items(&self, params: SearchParams) -> Result<Vec<WorkshopItem>> {
        let query_type = match params.sort_by {
            SortType::RankedByVote => 0,
            SortType::RankedByPublicationDate => 1,
            SortType::RankedByTrend => 3,
        };

        let mut form_params = HashMap::new();
        form_params.insert("query_type", query_type.to_string());
        form_params.insert("page", params.page.to_string());
        form_params.insert("numperpage", params.per_page.to_string());
        form_params.insert("creator_appid", WALLPAPER_ENGINE_APP_ID.to_string());
        form_params.insert("appid", WALLPAPER_ENGINE_APP_ID.to_string());
        form_params.insert("return_vote_data", "1".to_string());
        form_params.insert("return_tags", "1".to_string());
        form_params.insert("return_previews", "1".to_string());

        if let Some(ref query) = params.query {
            form_params.insert("search_text", query.clone());
        }

        if let Some(key) = self.get_api_key().await {
            form_params.insert("key", key);
        }

        // Add days parameter for trend/time-based queries
        if let Some(days) = params.days {
            // Clamp to valid range 1-7
            let days_clamped = days.clamp(1, 7);
            form_params.insert("days", days_clamped.to_string());
            form_params.insert("include_recent_votes_only", "true".to_string());
        }

        // Build tag parameters separately to handle array notation
        let mut tag_params: Vec<(String, String)> = Vec::new();

        if !params.tags.is_empty() {
            // Separate "Everyone" tag from other category tags
            let mut category_tags = Vec::new();
            let mut exclude_mature = false;

            for tag in &params.tags {
                if tag == "Everyone" {
                    exclude_mature = true;
                } else {
                    category_tags.push(tag.as_str());
                }
            }

            // Add category tags if any using array notation
            if !category_tags.is_empty() {
                log::info!(
                    "Adding requiredtags with array notation: {:?}",
                    category_tags
                );
                for (i, tag) in category_tags.iter().enumerate() {
                    tag_params.push((format!("requiredtags[{}]", i), tag.to_string()));
                }
                form_params.insert("match_all_tags", "false".to_string());
            }

            // Exclude mature and questionable content if Everyone was selected
            if exclude_mature {
                log::info!("Excluding Mature and Questionable content via excludedtags");
                // Add excluded tags using array notation
                tag_params.push(("excludedtags[0]".to_string(), "Mature".to_string()));
                tag_params.push(("excludedtags[1]".to_string(), "Questionable".to_string()));
            }
        }

        let url = format!("{}/IPublishedFileService/QueryFiles/v1/", STEAM_API_BASE);

        log::info!(
            "Steam API request: query_type={}, page={}, numperpage={}, tags={:?}",
            query_type,
            params.page,
            params.per_page,
            params.tags
        );

        let response = self
            .client
            .get(&url)
            .query(&form_params)
            .query(&tag_params)
            .send()
            .await
            .context("Failed to send search request")?;

        let status = response.status();
        if status == reqwest::StatusCode::FORBIDDEN || status == reqwest::StatusCode::UNAUTHORIZED {
            return Err(anyhow::anyhow!(if self.get_api_key().await.is_none() {
                "Workshop search needs a Steam Web API key (Settings > Steam API Key)".to_string()
            } else {
                format!("Steam rejected the API key (HTTP {status}); check it in Settings")
            }));
        }
        if !status.is_success() {
            return Err(anyhow::anyhow!(
                "Steam Workshop search failed: HTTP {status}"
            ));
        }

        let json: serde_json::Value = response
            .json()
            .await
            .context("Failed to parse search response")?;

        log::info!(
            "Steam API response: total={}",
            json["response"]["total"].as_u64().unwrap_or(0)
        );
        log::debug!(
            "Full API response structure: {}",
            serde_json::to_string_pretty(&json).unwrap_or_default()
        );

        // Handle case where Steam API returns 0 results (no publishedfiledetails array)
        let details_array = match json["response"]["publishedfiledetails"].as_array() {
            Some(array) => array,
            None => {
                let total = json["response"]["total"].as_u64().unwrap_or(0);
                log::info!(
                    "No publishedfiledetails in response (total={}), returning empty results",
                    total
                );
                return Ok(Vec::new());
            }
        };

        log::info!("Raw array has {} items", details_array.len());

        let mut items = Vec::new();
        for (i, item) in details_array.iter().enumerate() {
            match serde_json::from_value::<WorkshopItem>(item.clone()) {
                Ok(workshop_item) => {
                    items.push(workshop_item);
                }
                Err(e) => {
                    log::error!("Failed to deserialize item {}: {}", i, e);
                    log::error!(
                        "Item JSON: {}",
                        serde_json::to_string_pretty(item).unwrap_or_default()
                    );
                }
            }
        }

        log::info!(
            "Successfully parsed {} out of {} items",
            items.len(),
            details_array.len()
        );

        Ok(items)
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

    /// Get recent workshop items
    pub async fn get_recent_items(&self, count: u32) -> Result<Vec<WorkshopItem>> {
        let params = SearchParams {
            per_page: count,
            sort_by: SortType::RankedByPublicationDate,
            ..Default::default()
        };

        self.search_items(params).await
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

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    #[ignore = "requires live Steam API (set STEAM_API_KEY to run)"]
    async fn test_get_recent_items() {
        let client = WorkshopClient::new(None);
        let items = client.get_recent_items(10).await;
        assert!(items.is_ok());
    }
}
