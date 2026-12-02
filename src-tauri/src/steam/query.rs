//! Workshop browsing: every filter and ordering Steam's Workshop offers for
//! Wallpaper Engine, and the curated Discover feed Wallpaper Engine itself shows.
//!
//! Steam's `QueryFiles` takes one tag list that is either all-of or any-of, and
//! ignores tag groups. "Anime or Nature, and Scene" therefore runs as one query per
//! any-of tag, and the pages are merged here.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::Mutex;

use super::api::{WorkshopClient, WorkshopItem};

const APP_ID: u32 = 431960;
const API: &str = "https://api.steampowered.com";
/// Wallpaper Engine's own curated Discover feed (public, no auth).
const EXPLORE_URL: &str = "https://www.wallpaperengineapi.com/api/explore/v1";
const EXPLORE_TTL: Duration = Duration::from_secs(6 * 3600);
pub const AGE_RATINGS: [&str; 3] = ["Everyone", "Questionable", "Mature"];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkshopSort {
    /// Most popular over `days` (Steam's "Most Popular").
    #[default]
    Trend,
    TopRated,
    MostSubscribed,
    MostUpvoted,
    Newest,
    RecentlyUpdated,
    /// Best match for the search text.
    Relevance,
    /// Favourited by the API key owner's Steam friends.
    FriendsFavorites,
}

impl WorkshopSort {
    fn query_type(self) -> u32 {
        match self {
            Self::TopRated => 0,
            Self::Newest => 1,
            Self::Trend => 3,
            Self::FriendsFavorites => 4,
            Self::MostSubscribed => 9,
            Self::MostUpvoted => 11,
            Self::Relevance => 12,
            Self::RecentlyUpdated => 21,
        }
    }

    /// `GetUserFiles` ordering, for a creator's wallpapers.
    fn user_sort(self) -> &'static str {
        match self {
            Self::Newest => "creationorder",
            Self::RecentlyUpdated => "lastupdated",
            Self::MostSubscribed => "totaluniquesubscribers",
            _ => "vote",
        }
    }
}

/// One Browse search, as the UI states it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WorkshopQuery {
    pub text: Option<String>,
    /// Match the text as one phrase.
    pub exact: bool,
    pub sort: WorkshopSort,
    /// Window for `Trend`, 1..=365 days.
    pub days: Option<u32>,
    /// Every one of these tags (type, resolution, features…).
    pub all_tags: Vec<String>,
    /// Groups of which each needs at least one tag (genres in "any" mode,
    /// resolutions).
    pub any_of: Vec<Vec<String>>,
    pub excluded_tags: Vec<String>,
    /// Allowed age ratings; empty means Everyone only.
    pub ages: Vec<String>,
    pub include_presets: bool,
    pub created_after: Option<i64>,
    pub created_before: Option<i64>,
    pub updated_after: Option<i64>,
    pub updated_before: Option<i64>,
    /// A creator's SteamID64: their wallpapers instead of the whole Workshop.
    pub creator: Option<String>,
    /// A collection's id: its wallpapers instead of the whole Workshop.
    pub collection: Option<String>,
    pub page: u32,
    pub per_page: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct WorkshopPage {
    pub items: Vec<WorkshopItem>,
    /// Steam's match count (an upper bound when any-of tags were merged).
    pub total: u64,
    pub has_more: bool,
}

/// Tags every query requires and excludes, before the any-of split.
fn base_tags(q: &WorkshopQuery) -> (Vec<String>, Vec<String>) {
    let mut all: Vec<String> = q.all_tags.clone();
    let mut excluded: Vec<String> = q.excluded_tags.clone();
    // Assets and (unless asked for) presets are not wallpapers; application
    // wallpapers were withdrawn from the Workshop and Mural cannot run them.
    excluded.push("Asset".into());
    excluded.push("Application".into());
    if !q.include_presets {
        excluded.push("Preset".into());
    }
    let ages: Vec<&str> = if q.ages.is_empty() {
        vec!["Everyone"]
    } else {
        AGE_RATINGS
            .iter()
            .copied()
            .filter(|a| q.ages.iter().any(|x| x == a))
            .collect()
    };
    match ages.len() {
        0 | 3 => {}
        1 => all.push(ages[0].into()),
        _ => excluded.extend(
            AGE_RATINGS
                .iter()
                .filter(|a| !ages.contains(a))
                .map(|a| a.to_string()),
        ),
    }
    dedup(&mut all);
    dedup(&mut excluded);
    excluded.retain(|t| !all.contains(t));
    (all, excluded)
}

/// End of an open date range. Steam returns nothing for a far-future end
/// (u32::MAX), so use "tomorrow".
fn open_end() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
        + 86_400
}

fn dedup(v: &mut Vec<String>) {
    let mut seen = HashSet::new();
    v.retain(|t| !t.trim().is_empty() && seen.insert(t.clone()));
}

/// Most queries one search may fan out to.
pub const MAX_FANOUT: usize = 16;

/// The `QueryFiles` request bodies for a search: one, or one per combination
/// of any-of tags. Errors when that would exceed [`MAX_FANOUT`].
pub fn query_bodies(q: &WorkshopQuery) -> Result<Vec<Value>> {
    let (all, excluded) = base_tags(q);
    let mut groups: Vec<Vec<String>> = Vec::new();
    let mut required = all;
    for g in &q.any_of {
        let mut g = g.clone();
        dedup(&mut g);
        if g.is_empty() || g.iter().any(|t| required.contains(t)) {
            continue; // already satisfied
        }
        if g.len() == 1 {
            required.push(g.remove(0));
        } else {
            groups.push(g);
        }
    }

    let per_page = q.per_page.clamp(1, 100);
    let page = q.page.max(1);
    let body = |required: Vec<String>, match_all: bool, n: u32| {
        let mut b = json!({
            "query_type": q.sort.query_type(),
            "page": page,
            "numperpage": n,
            "appid": APP_ID,
            "creator_appid": APP_ID,
            "requiredtags": required,
            "excludedtags": excluded,
            "match_all_tags": match_all,
            "return_tags": true,
            "return_vote_data": true,
            "return_previews": true,
            "return_details": true,
        });
        if let Some(text) = q.text.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
            b["search_text"] = json!(if q.exact {
                format!("\"{}\"", text.trim_matches('"'))
            } else {
                text.to_string()
            });
        }
        if q.sort == WorkshopSort::Trend {
            b["days"] = json!(q.days.unwrap_or(7).clamp(1, 365));
            b["include_recent_votes_only"] = json!(true);
        }
        if q.created_after.is_some() || q.created_before.is_some() {
            b["date_range_created"] = json!({
                "timestamp_start": q.created_after.unwrap_or(0),
                "timestamp_end": q.created_before.unwrap_or_else(open_end),
            });
        }
        if q.updated_after.is_some() || q.updated_before.is_some() {
            b["date_range_updated"] = json!({
                "timestamp_start": q.updated_after.unwrap_or(0),
                "timestamp_end": q.updated_before.unwrap_or_else(open_end),
            });
        }
        b
    };

    if groups.is_empty() {
        return Ok(vec![body(required, true, per_page)]);
    }
    // Nothing else required: Steam's own any-of does it in one query.
    if groups.len() == 1 && required.is_empty() {
        return Ok(vec![body(groups.remove(0), false, per_page)]);
    }
    let combos = groups.iter().map(Vec::len).product::<usize>();
    if combos > MAX_FANOUT {
        anyhow::bail!(
            "That needs {combos} separate Steam searches; pick fewer genres or resolutions (at most {MAX_FANOUT} combinations), or switch genres to match all"
        );
    }
    let mut sets: Vec<Vec<String>> = vec![required];
    for g in &groups {
        sets = sets
            .iter()
            .flat_map(|base| {
                g.iter().map(move |t| {
                    let mut r = base.clone();
                    r.push(t.clone());
                    r
                })
            })
            .collect();
    }
    let each = per_page.div_ceil(combos as u32).max(10);
    Ok(sets.into_iter().map(|r| body(r, true, each)).collect())
}

/// Merge fanned-out pages: drop duplicates, then order by the sort's own key
/// where the result carries it, or interleave where Steam's ranking is opaque.
pub fn merge_pages(sort: WorkshopSort, pages: Vec<Vec<WorkshopItem>>) -> Vec<WorkshopItem> {
    let mut seen = HashSet::new();
    let key: Option<fn(&WorkshopItem) -> f64> = match sort {
        WorkshopSort::TopRated => {
            Some(|i| i.vote_data.as_ref().map_or(0.0, |v| f64::from(v.score)))
        }
        WorkshopSort::MostUpvoted => {
            Some(|i| i.vote_data.as_ref().map_or(0.0, |v| f64::from(v.votes_up)))
        }
        WorkshopSort::MostSubscribed => Some(|i| f64::from(i.subscriptions)),
        WorkshopSort::Newest => Some(|i| i.time_created as f64),
        WorkshopSort::RecentlyUpdated => Some(|i| i.time_updated as f64),
        _ => None,
    };
    let mut out = Vec::new();
    match key {
        Some(k) => {
            for item in pages.into_iter().flatten() {
                if seen.insert(item.publishedfileid.clone()) {
                    out.push(item);
                }
            }
            out.sort_by(|a, b| k(b).total_cmp(&k(a)));
        }
        None => {
            let mut iters: Vec<_> = pages.into_iter().map(|p| p.into_iter()).collect();
            loop {
                let mut any = false;
                for it in iters.iter_mut() {
                    if let Some(item) = it.next() {
                        any = true;
                        if seen.insert(item.publishedfileid.clone()) {
                            out.push(item);
                        }
                    }
                }
                if !any {
                    break;
                }
            }
        }
    }
    out
}

fn parse_items(v: &Value) -> Vec<WorkshopItem> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(
                    |i| match serde_json::from_value::<WorkshopItem>(i.clone()) {
                        Ok(item) => Some(item),
                        Err(e) => {
                            log::debug!("Skipping unparsable Workshop item: {e}");
                            None
                        }
                    },
                )
                .collect()
        })
        .unwrap_or_default()
}

/// One Steam Web API call with an `input_json` body (needed for nested fields
/// such as date ranges).
async fn call_input_json(
    client: reqwest::Client,
    key: String,
    method: &'static str,
    body: Value,
) -> Result<Value> {
    let resp = client
        .get(format!("{API}/{method}/v1/"))
        .query(&[("key", key.as_str()), ("input_json", &body.to_string())])
        .send()
        .await
        .with_context(|| format!("Steam {method} request failed"))?;
    let status = resp.status();
    if status == reqwest::StatusCode::FORBIDDEN || status == reqwest::StatusCode::UNAUTHORIZED {
        anyhow::bail!("Steam rejected the API key (HTTP {status}); check it in Settings");
    }
    if !status.is_success() {
        anyhow::bail!("Steam {method} failed: HTTP {status}");
    }
    let v: Value = resp
        .json()
        .await
        .context("Steam sent an unreadable reply")?;
    Ok(v["response"].clone())
}

impl WorkshopClient {
    async fn key(&self) -> Result<String> {
        self.get_api_key()
            .await
            .context("Workshop browsing needs a Steam Web API key (Settings > Steam API Key)")
    }

    async fn get_input_json(&self, method: &'static str, body: &Value) -> Result<Value> {
        call_input_json(self.client.clone(), self.key().await?, method, body.clone()).await
    }

    /// Run a Browse search.
    pub async fn query(&self, q: &WorkshopQuery) -> Result<WorkshopPage> {
        if let Some(steamid) = q.creator.as_deref() {
            return self.creator_files(steamid, q).await;
        }
        if let Some(id) = q.collection.as_deref() {
            return self.collection_files(id, q).await;
        }
        let bodies = query_bodies(q)?;
        let key = self.key().await?;
        let mut set = tokio::task::JoinSet::new();
        for (i, b) in bodies.iter().enumerate() {
            let (client, key, b) = (self.client.clone(), key.clone(), b.clone());
            set.spawn(async move {
                (
                    i,
                    call_input_json(client, key, "IPublishedFileService/QueryFiles", b).await,
                )
            });
        }
        let mut replies: Vec<Option<Result<Value>>> = (0..bodies.len()).map(|_| None).collect();
        while let Some(done) = set.join_next().await {
            let (i, r) = done.context("Workshop query task failed")?;
            replies[i] = Some(r);
        }
        let replies = replies
            .into_iter()
            .map(|r| r.unwrap_or_else(|| Err(anyhow::anyhow!("missing reply"))));
        let mut pages = Vec::new();
        let (mut total, mut has_more) = (0u64, false);
        for (body, reply) in bodies.iter().zip(replies) {
            let r = reply?;
            let t = r["total"].as_u64().unwrap_or(0);
            let shown = u64::from(body["page"].as_u64().unwrap_or(1) as u32)
                * body["numperpage"].as_u64().unwrap_or(0);
            total += t;
            has_more |= shown < t;
            pages.push(parse_items(&r["publishedfiledetails"]));
        }
        Ok(WorkshopPage {
            items: merge_pages(q.sort, pages),
            total,
            has_more,
        })
    }

    async fn creator_files(&self, steamid: &str, q: &WorkshopQuery) -> Result<WorkshopPage> {
        let (all, excluded) = base_tags(q);
        let per_page = q.per_page.clamp(1, 100);
        let body = json!({
            "steamid": steamid,
            "appid": APP_ID,
            "page": q.page.max(1),
            "numperpage": per_page,
            "type": "myfiles",
            "sortmethod": q.sort.user_sort(),
            "requiredtags": all,
            "excludedtags": excluded,
            "return_tags": true,
            "return_vote_data": true,
            "return_previews": true,
        });
        let r = self
            .get_input_json("IPublishedFileService/GetUserFiles", &body)
            .await?;
        let total = r["total"].as_u64().unwrap_or(0);
        Ok(WorkshopPage {
            items: parse_items(&r["publishedfiledetails"]),
            total,
            has_more: u64::from(q.page.max(1) * per_page) < total,
        })
    }

    async fn collection_files(&self, id: &str, q: &WorkshopQuery) -> Result<WorkshopPage> {
        let resp = self
            .client
            .post(format!(
                "{API}/ISteamRemoteStorage/GetCollectionDetails/v1/"
            ))
            .form(&[("collectioncount", "1"), ("publishedfileids[0]", id)])
            .send()
            .await
            .context("Steam collection request failed")?;
        let v: Value = resp
            .json()
            .await
            .context("Steam sent an unreadable collection")?;
        let ids: Vec<String> = v["response"]["collectiondetails"][0]["children"]
            .as_array()
            .map(|c| {
                c.iter()
                    .filter_map(|x| x["publishedfileid"].as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        let per_page = q.per_page.clamp(1, 100) as usize;
        let start = (q.page.max(1) as usize - 1) * per_page;
        let slice: Vec<String> = ids.iter().skip(start).take(per_page).cloned().collect();
        let items = if slice.is_empty() {
            Vec::new()
        } else {
            self.get_details_full(&slice).await?
        };
        Ok(WorkshopPage {
            items,
            total: ids.len() as u64,
            has_more: start + per_page < ids.len(),
        })
    }

    /// Item details with tags and votes, in the order asked for.
    pub async fn get_details_full(&self, ids: &[String]) -> Result<Vec<WorkshopItem>> {
        let body = json!({
            "publishedfileids": ids,
            "includetags": true,
            "includevotes": true,
            "includeadditionalpreviews": false,
        });
        let r = self
            .get_input_json("IPublishedFileService/GetDetails", &body)
            .await?;
        let items = parse_items(&r["publishedfiledetails"]);
        // Withdrawn items come back without a title; keep only real ones.
        Ok(items.into_iter().filter(|i| !i.title.is_empty()).collect())
    }
}

/// One entry of Wallpaper Engine's Discover feed.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiscoverEntry {
    /// "creator", "keyword" or "collection".
    pub category: String,
    #[serde(default)]
    pub itemid: Option<String>,
    #[serde(default)]
    pub keyword: Option<String>,
    #[serde(default)]
    pub exact: bool,
    #[serde(default)]
    pub querytypes: Vec<String>,
    /// Genres the entry is about, for weighting by the user's taste.
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub includetags: Vec<String>,
    #[serde(default)]
    pub excludetags: Vec<String>,
    #[serde(default)]
    pub coversubmission: Option<String>,
}

#[derive(Default)]
pub struct ExploreCache(Mutex<Option<(Instant, Vec<DiscoverEntry>)>>);

impl ExploreCache {
    /// Wallpaper Engine's curated rows, cached for six hours. An unreachable
    /// feed returns the last good copy, or nothing (Mural's own rows still show).
    pub async fn get(&self, client: &reqwest::Client) -> Vec<DiscoverEntry> {
        let mut slot = self.0.lock().await;
        if let Some((at, entries)) = slot.as_ref() {
            if at.elapsed() < EXPLORE_TTL {
                return entries.clone();
            }
        }
        match fetch_explore(client).await {
            Ok(entries) => {
                *slot = Some((Instant::now(), entries.clone()));
                entries
            }
            Err(e) => {
                log::warn!("Wallpaper Engine's Discover feed is unavailable: {e:#}");
                slot.as_ref().map(|(_, e)| e.clone()).unwrap_or_default()
            }
        }
    }
}

async fn fetch_explore(client: &reqwest::Client) -> Result<Vec<DiscoverEntry>> {
    let v: Value = client
        .get(EXPLORE_URL)
        .timeout(Duration::from_secs(8))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    Ok(parse_explore(&v))
}

pub fn parse_explore(v: &Value) -> Vec<DiscoverEntry> {
    v["response"]["items"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|i| serde_json::from_value::<DiscoverEntry>(i.clone()).ok())
                .filter(|e| matches!(e.category.as_str(), "creator" | "keyword" | "collection"))
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tags(b: &Value, k: &str) -> Vec<String> {
        b[k].as_array()
            .unwrap()
            .iter()
            .map(|t| t.as_str().unwrap().to_string())
            .collect()
    }

    #[test]
    fn defaults_to_everyone_wallpapers_trending_this_week() {
        let b = &query_bodies(&WorkshopQuery {
            per_page: 30,
            ..Default::default()
        })
        .unwrap()[0];
        assert_eq!(b["query_type"], 3);
        assert_eq!(b["days"], 7);
        assert_eq!(tags(b, "requiredtags"), ["Everyone"]);
        assert_eq!(tags(b, "excludedtags"), ["Asset", "Application", "Preset"]);
        assert_eq!(b["match_all_tags"], true);
    }

    #[test]
    fn all_of_tags_really_are_all_of() {
        // Mural used to send Scene + 4K as any-of, which returned 5x too much.
        let q = WorkshopQuery {
            all_tags: vec!["Scene".into(), "3840 x 2160".into()],
            ..Default::default()
        };
        let b = &query_bodies(&q).unwrap()[0];
        assert_eq!(b["match_all_tags"], true);
        assert_eq!(
            tags(b, "requiredtags"),
            ["Scene", "3840 x 2160", "Everyone"]
        );
    }

    #[test]
    fn any_of_genres_with_other_tags_fans_out_one_query_each() {
        let q = WorkshopQuery {
            all_tags: vec!["Scene".into()],
            any_of: vec![vec!["Anime".into(), "Nature".into()]],
            per_page: 30,
            ..Default::default()
        };
        let b = query_bodies(&q).unwrap();
        assert_eq!(b.len(), 2);
        assert_eq!(tags(&b[0], "requiredtags"), ["Scene", "Everyone", "Anime"]);
        assert_eq!(tags(&b[1], "requiredtags"), ["Scene", "Everyone", "Nature"]);
        assert_eq!(b[0]["numperpage"], 15);
    }

    #[test]
    fn any_of_alone_is_one_steam_any_query() {
        let q = WorkshopQuery {
            any_of: vec![vec!["Anime".into(), "Nature".into()]],
            ages: AGE_RATINGS.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        };
        let b = query_bodies(&q).unwrap();
        assert_eq!(b.len(), 1);
        assert_eq!(b[0]["match_all_tags"], false);
        assert_eq!(tags(&b[0], "requiredtags"), ["Anime", "Nature"]);
    }

    #[test]
    fn two_age_ratings_exclude_the_third() {
        let q = WorkshopQuery {
            ages: vec!["Everyone".into(), "Questionable".into()],
            ..Default::default()
        };
        let b = &query_bodies(&q).unwrap()[0];
        assert!(tags(b, "requiredtags").is_empty());
        assert!(tags(b, "excludedtags").contains(&"Mature".to_string()));
    }

    #[test]
    fn trend_window_reaches_a_year_and_exact_quotes_the_phrase() {
        let q = WorkshopQuery {
            days: Some(400),
            text: Some("rainy night".into()),
            exact: true,
            include_presets: true,
            created_after: Some(100),
            ..Default::default()
        };
        let b = &query_bodies(&q).unwrap()[0];
        assert_eq!(b["days"], 365);
        assert_eq!(b["search_text"], "\"rainy night\"");
        assert!(!tags(b, "excludedtags").contains(&"Preset".to_string()));
        assert_eq!(b["date_range_created"]["timestamp_start"], 100);
        assert!(b.get("date_range_updated").is_none());
    }

    #[test]
    fn two_any_groups_fan_out_over_combinations_with_a_cap() {
        let q = WorkshopQuery {
            any_of: vec![
                vec!["Anime".into(), "Nature".into()],
                vec!["1920 x 1080".into(), "Ultrawide 3440 x 1440".into()],
            ],
            ..Default::default()
        };
        let b = query_bodies(&q).unwrap();
        assert_eq!(b.len(), 4);
        assert_eq!(
            tags(&b[3], "requiredtags"),
            ["Everyone", "Nature", "Ultrawide 3440 x 1440"]
        );
        let big = WorkshopQuery {
            any_of: vec![
                (0..5).map(|i| i.to_string()).collect(),
                (0..4).map(|i| format!("r{i}")).collect(),
            ],
            ..Default::default()
        };
        assert!(query_bodies(&big).is_err());
    }

    fn item(id: &str, subs: u32) -> WorkshopItem {
        serde_json::from_value(json!({
            "publishedfileid": id, "title": id, "creator": "1", "file_size": "1",
            "preview_url": "", "subscriptions": subs
        }))
        .unwrap()
    }

    #[test]
    fn merge_dedups_and_orders_by_the_sort_key() {
        let m = merge_pages(
            WorkshopSort::MostSubscribed,
            vec![
                vec![item("a", 5), item("b", 1)],
                vec![item("a", 5), item("c", 9)],
            ],
        );
        let ids: Vec<_> = m.iter().map(|i| i.publishedfileid.as_str()).collect();
        assert_eq!(ids, ["c", "a", "b"]);
        let m = merge_pages(
            WorkshopSort::Trend,
            vec![vec![item("a", 0), item("b", 0)], vec![item("c", 0)]],
        );
        let ids: Vec<_> = m.iter().map(|i| i.publishedfileid.as_str()).collect();
        assert_eq!(ids, ["a", "c", "b"]);
    }

    #[test]
    fn explore_feed_keeps_known_categories() {
        let v = json!({"response": {"items": [
            {"category": "creator", "itemid": "7656", "querytypes": ["published_votes"], "tags": ["Anime"], "coversubmission": "1"},
            {"category": "keyword", "keyword": "Rain", "querytypes": ["top_rated"], "includetags": ["Approved"]},
            {"category": "highlight"}
        ]}});
        let e = parse_explore(&v);
        assert_eq!(e.len(), 2);
        assert_eq!(e[1].keyword.as_deref(), Some("Rain"));
    }
}

#[cfg(test)]
mod live {
    use super::*;

    /// Runs against Steam with the keyring's API key: `cargo test -- --ignored live_`.
    #[tokio::test]
    #[ignore]
    async fn live_queries() {
        let c = WorkshopClient::new(crate::steam::api::get_api_key_from_keyring());
        let any = WorkshopQuery {
            all_tags: vec!["Scene".into()],
            any_of: vec![vec!["Anime".into(), "Nature".into()]],
            sort: WorkshopSort::MostSubscribed,
            per_page: 20,
            ..Default::default()
        };
        let p = c.query(&any).await.unwrap();
        assert!(p.items.len() >= 15 && p.has_more, "{} items", p.items.len());
        for i in &p.items {
            let t: Vec<_> = i.tags.iter().map(|t| t.tag.as_str()).collect();
            assert!(
                t.contains(&"Scene") && (t.contains(&"Anime") || t.contains(&"Nature")),
                "{t:?}"
            );
            assert!(t.contains(&"Everyone"), "{t:?}");
        }
        let year = WorkshopQuery {
            days: Some(365),
            updated_after: Some(1_700_000_000),
            per_page: 5,
            ..Default::default()
        };
        assert_eq!(c.query(&year).await.unwrap().items.len(), 5);
        let creator = WorkshopQuery {
            creator: Some("76561198219876757".into()),
            per_page: 5,
            ..Default::default()
        };
        assert!(!c.query(&creator).await.unwrap().items.is_empty());
        let coll = WorkshopQuery {
            collection: Some("2852303026".into()),
            per_page: 5,
            ..Default::default()
        };
        let cp = c.query(&coll).await.unwrap();
        assert!(
            cp.total > 5 && !cp.items.is_empty(),
            "{} / {}",
            cp.items.len(),
            cp.total
        );
        let feed = c.explore.get(&c.client).await;
        assert!(feed.len() > 50, "{}", feed.len());
        eprintln!(
            "live ok: any={} total~{} coll={}/{} feed={}",
            p.items.len(),
            p.total,
            cp.items.len(),
            cp.total,
            feed.len()
        );
    }
}
