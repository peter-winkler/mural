//! Mural's one point of contact with Steam.
//!
//! Everything Mural asks of Steam goes through [`Steam`]: signing in and
//! downloading through DepotDownloader ([`session`], [`depot`]), the Workshop
//! Web API and its key ([`api`], [`query`], [`key`]), Wallpaper Engine's
//! Discover feed, and finding Steam folders on disk. The app holds one
//! [`Steam`] and asks it for one [`SteamStatus`].
//!
//! Two credentials, because Steam needs both: the sign-in session for
//! downloads (DepotDownloader keeps a revocable token, never a password), and
//! a Web API key for Workshop search and details, which refuse requests
//! without one and don't accept the session instead.

pub mod api;
pub mod depot;
pub mod key;
pub mod query;
pub mod session;

pub use api::{WorkshopClient, WorkshopItem};
pub use depot::{
    DepotDownloader, OutputParser, SignIn, SignInEvent, SignInMethod, WALLPAPER_ENGINE_APP,
};
pub use key::KeySource;
pub use session::{
    managed_wallpaper_engine_dir, steam_root, wallpaper_engine_assets, SignInState, SteamSession,
    SteamStatus, WallpaperEngineAssets,
};

use anyhow::Result;
use std::sync::Arc;
use tokio::sync::RwLock;

/// Whose key it is, for the account it was checked against.
#[derive(Debug, Clone, Copy, PartialEq)]
struct KeyOwnerCheck {
    steam_id: u64,
    generation: u64,
    is_account: Option<bool>,
}

/// What [`Steam::unsubscribe`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Unsubscribed {
    /// Steam removed it from the account's subscriptions.
    Done,
    /// There is no Web API key, so Steam wasn't asked.
    NoKey,
    /// The key belongs to another account (or that isn't known yet), so
    /// asking would have unsubscribed the wrong account.
    KeyIsAnotherAccount,
}

pub struct Steam {
    pub session: SteamSession,
    pub workshop: WorkshopClient,
    key_source: RwLock<Option<KeySource>>,
    /// Bumped whenever the key changes, so an old ownership check is dropped.
    key_generation: std::sync::atomic::AtomicU64,
    key_owner: Arc<RwLock<Option<KeyOwnerCheck>>>,
}

impl Default for Steam {
    fn default() -> Self {
        Self::new()
    }
}

impl Steam {
    /// Mural's Steam folder, DepotDownloader if installed, and the key from
    /// the keyring (or `STEAM_API_KEY`).
    pub fn new() -> Self {
        let loaded = key::load();
        match &loaded {
            Some((_, source)) => log::info!("Steam API key loaded ({source:?})"),
            None => log::warn!("No Steam API key: Workshop search needs one (Settings > Steam)"),
        }
        Self {
            session: SteamSession::new(),
            workshop: WorkshopClient::new(loaded.as_ref().map(|(k, _)| k.clone())),
            key_source: RwLock::new(loaded.map(|(_, s)| s)),
            key_generation: Default::default(),
            key_owner: Default::default(),
        }
    }

    /// Sign-in, downloads folder and the Web API key, in one.
    pub async fn status(&self) -> SteamStatus {
        let mut status = self.session.status().await;
        let key = self.workshop.get_api_key().await;
        status.api_key = key.as_deref().map(key::masked);
        status.api_key_source = *self.key_source.read().await;
        status.api_key_is_account = match key {
            Some(_) => self.key_is_account().await,
            None => None,
        };
        status
    }

    /// Save a key to the keyring and use it, or (`None`) forget it.
    pub async fn set_api_key(&self, new: Option<String>) -> Result<()> {
        let new = new.map(|k| k.trim().to_string()).filter(|k| !k.is_empty());
        match &new {
            Some(k) => key::store(k)?,
            None => key::delete()?,
        }
        // Without a stored key, fall back to the environment's, as at start.
        let in_use = match new {
            Some(k) => Some((k, KeySource::Keyring)),
            None => key::load(),
        };
        *self.key_source.write().await = in_use.as_ref().map(|(_, s)| *s);
        self.workshop.set_api_key(in_use.map(|(k, _)| k)).await;
        self.key_generation
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        *self.key_owner.write().await = None;
        Ok(())
    }

    /// Whether the key belongs to the signed-in account. Answers from the
    /// last check and starts a new one in the background when the account or
    /// key changed, so status polls never wait on Steam.
    async fn key_is_account(&self) -> Option<bool> {
        let steam_id = self.session.steam_id().await?;
        let generation = self
            .key_generation
            .load(std::sync::atomic::Ordering::SeqCst);
        let current = *self.key_owner.read().await;
        if let Some(c) = current.filter(|c| c.steam_id == steam_id && c.generation == generation) {
            return c.is_account;
        }
        // Mark it in flight so later polls don't start another check.
        *self.key_owner.write().await = Some(KeyOwnerCheck {
            steam_id,
            generation,
            is_account: None,
        });
        let owner = self.key_owner.clone();
        let client = self.workshop.client.clone();
        let key = self.workshop.get_api_key().await?;
        tokio::spawn(async move {
            let is_account = api::key_owned_by(&client, &key, steam_id).await;
            let mut slot = owner.write().await;
            if slot.is_some_and(|c| c.steam_id == steam_id && c.generation == generation) {
                *slot = Some(KeyOwnerCheck {
                    steam_id,
                    generation,
                    is_account,
                });
            }
        });
        None
    }

    /// Unsubscribe the signed-in account from a Workshop item. Steam applies
    /// a key's unsubscribe to the key's owner, so this only asks Steam when
    /// that is the signed-in account.
    pub async fn unsubscribe(&self, workshop_id: &str) -> Result<Unsubscribed> {
        if self.workshop.get_api_key().await.is_none() {
            return Ok(Unsubscribed::NoKey);
        }
        let Some(steam_id) = self.session.steam_id().await else {
            return Ok(Unsubscribed::KeyIsAnotherAccount);
        };
        if self.workshop.key_owned_by(steam_id).await != Some(true) {
            return Ok(Unsubscribed::KeyIsAnotherAccount);
        }
        self.workshop.unsubscribe_from_workshop(workshop_id).await?;
        Ok(Unsubscribed::Done)
    }
}
