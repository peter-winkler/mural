//! Mural's own Steam account, through DepotDownloader.
//!
//! Sign-in works the way the Steam client's does: scan a QR code with the
//! Steam app, or type a password and approve in the app (or enter a Steam
//! Guard code). Only a revocable session token is kept, never the password,
//! and it lives in Mural's data folder, so Mural can use a different account
//! from a desktop Steam client.
//!
//! Workshop items download into Mural's folder. Items a desktop Steam client
//! already downloaded are read where they are.

use crate::depot::{DepotDownloader, SignIn, SignInEvent, SignInMethod, WALLPAPER_ENGINE_APP};
use anyhow::{anyhow, Result};
use directories::BaseDirs;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::{Mutex, RwLock};

/// What the sign-in screen shows.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum SignInState {
    #[default]
    Idle,
    /// Starting DepotDownloader / contacting Steam.
    Connecting,
    /// Scan this code; `rows` are module rows, `true` is dark.
    Qr {
        rows: Vec<Vec<bool>>,
    },
    /// Approve the sign-in in the Steam app.
    Approve,
    /// Type a Steam Guard code.
    Code {
        email: Option<String>,
        previous_wrong: bool,
    },
    Failed {
        message: String,
    },
}

/// The Steam account as the UI sees it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SteamStatus {
    /// DepotDownloader was found.
    pub available: bool,
    /// The account with a saved session, or the last one when it expired.
    pub account: Option<String>,
    /// The saved session was rejected; sign in again.
    pub expired: bool,
    /// Whether the account owns Wallpaper Engine, once known.
    pub owns_wallpaper_engine: Option<bool>,
    pub sign_in: SignInState,
    /// Where Mural keeps its downloads.
    pub library_dir: String,
    /// The Web API key, masked (last four characters), when one is set.
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub api_key_source: Option<crate::key::KeySource>,
    /// Whether the key belongs to the signed-in account, once checked. The key
    /// acts for its owner, so Remove only unsubscribes when this is true.
    #[serde(default)]
    pub api_key_is_account: Option<bool>,
}

/// Remembered between runs (no secrets).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Remembered {
    account: Option<String>,
    owns_wallpaper_engine: Option<bool>,
    expired: bool,
}

pub struct SteamSession {
    dd: Option<DepotDownloader>,
    root: PathBuf,
    remembered: Arc<RwLock<Remembered>>,
    sign_in_state: Arc<RwLock<SignInState>>,
    sign_in: Arc<Mutex<Option<SignIn>>>,
    /// Bumped by every start and cancel; a sign-in task only reports while
    /// its generation is current.
    generation: Arc<std::sync::atomic::AtomicU64>,
    /// One DepotDownloader run with the session at a time.
    downloads: Arc<Mutex<()>>,
    /// Wallpaper Engine asset install in progress (percent), and its last error.
    we_install: Arc<RwLock<(Option<f32>, Option<String>)>>,
}

/// Wallpaper Engine's shared assets (shaders, materials, particles), which
/// Workshop scenes reference and linux-wallpaperengine needs.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WallpaperEngineAssets {
    /// The assets folder in use, if any.
    pub path: Option<String>,
    /// "mural" (downloaded by Mural) or "steam" (a desktop Steam install).
    pub source: Option<String>,
    /// Size of Mural's own copy in bytes (0 when none).
    pub managed_bytes: u64,
    /// Install or update running: percent done.
    pub progress: Option<f32>,
    pub error: Option<String>,
}

/// Mural's own copy of Wallpaper Engine's install folder.
pub fn managed_wallpaper_engine_dir() -> PathBuf {
    steam_root().join("steamapps/common/wallpaper_engine")
}

/// Wallpaper Engine's `assets` folder: Mural's own copy first, then a
/// desktop Steam install's.
pub fn wallpaper_engine_assets() -> Option<(PathBuf, &'static str)> {
    let home = home();
    let candidates = [
        (managed_wallpaper_engine_dir(), "mural"),
        (
            home.join(".steam/steam/steamapps/common/wallpaper_engine"),
            "steam",
        ),
        (
            home.join(".local/share/Steam/steamapps/common/wallpaper_engine"),
            "steam",
        ),
        (
            home.join(
                ".var/app/com.valvesoftware.Steam/data/Steam/steamapps/common/wallpaper_engine",
            ),
            "steam",
        ),
    ];
    candidates
        .into_iter()
        .map(|(d, src)| (d.join("assets"), src))
        .find(|(a, _)| a.join("shaders").is_dir())
}

fn dir_size(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => dir_size(&e.path()),
            Ok(_) => e.metadata().map(|m| m.len()).unwrap_or(0),
            Err(_) => 0,
        })
        .sum()
}

fn home() -> PathBuf {
    BaseDirs::new()
        .map(|d| d.home_dir().to_path_buf())
        .unwrap_or_else(|| PathBuf::from("/home"))
}

/// Mural's Steam folder: `<data>/mural/steam`.
pub fn steam_root() -> PathBuf {
    BaseDirs::new()
        .map(|d| d.data_dir().to_path_buf())
        .unwrap_or_else(|| home().join(".local/share"))
        .join("mural")
        .join("steam")
}

/// `steamapps/workshop/content/431960` under a Steam folder.
fn workshop_dir(steam: &Path) -> PathBuf {
    steam
        .join("steamapps/workshop/content")
        .join(WALLPAPER_ENGINE_APP.to_string())
}

impl SteamSession {
    pub fn new() -> Self {
        Self::with_root(steam_root(), DepotDownloader::locate())
    }

    fn with_root(root: PathBuf, program: Option<PathBuf>) -> Self {
        let dd = program.map(|p| DepotDownloader::new(p, root.join("state")));
        let mut remembered: Remembered = std::fs::read(root.join("account.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        if let Some(dd) = &dd {
            let saved = dd.saved_accounts();
            match (&remembered.account, saved.first()) {
                (Some(a), _) if saved.contains(a) => remembered.expired = false,
                (Some(_), _) => remembered.expired = true,
                (None, Some(a)) => remembered.account = Some(a.clone()),
                (None, None) => {}
            }
        }
        Self {
            dd,
            root,
            remembered: Arc::new(RwLock::new(remembered)),
            sign_in_state: Arc::new(RwLock::new(SignInState::Idle)),
            sign_in: Arc::new(Mutex::new(None)),
            generation: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            downloads: Arc::new(Mutex::new(())),
            we_install: Arc::new(RwLock::new((None, None))),
        }
    }

    fn dd(&self) -> Result<&DepotDownloader> {
        self.dd
            .as_ref()
            .ok_or_else(|| anyhow!("DepotDownloader is not installed"))
    }

    async fn remember(&self, f: impl FnOnce(&mut Remembered)) {
        let mut r = self.remembered.write().await;
        f(&mut r);
        save_remembered(&self.root, &r);
    }

    pub async fn status(&self) -> SteamStatus {
        let r = self.remembered.read().await.clone();
        SteamStatus {
            available: self.dd.is_some(),
            account: r.account,
            expired: r.expired,
            owns_wallpaper_engine: r.owns_wallpaper_engine,
            sign_in: self.sign_in_state.read().await.clone(),
            library_dir: workshop_dir(&self.root).display().to_string(),
            api_key: None,
            api_key_source: None,
            api_key_is_account: None,
        }
    }

    /// The signed-in account's SteamID, read from its saved session.
    pub async fn steam_id(&self) -> Option<u64> {
        let account = self.account().await?;
        self.dd
            .as_ref()?
            .saved_steam_ids()
            .into_iter()
            .find(|(a, _)| *a == account)
            .map(|(_, id)| id)
    }

    /// The account downloads use, when its session is usable.
    pub async fn account(&self) -> Option<String> {
        let r = self.remembered.read().await;
        r.account.clone().filter(|_| !r.expired)
    }

    /// Start signing in; any sign-in already running is cancelled.
    pub async fn start_sign_in(&self, method: SignInMethod) -> Result<()> {
        self.cancel_sign_in().await;
        *self.sign_in_state.write().await = SignInState::Connecting;
        let mut sign_in = match self.dd()?.sign_in(method).await {
            Ok(s) => s,
            Err(e) => {
                *self.sign_in_state.write().await = SignInState::Failed {
                    message: e.to_string(),
                };
                return Err(e);
            }
        };
        let mut events = std::mem::replace(&mut sign_in.events, tokio::sync::mpsc::channel(1).1);
        *self.sign_in.lock().await = Some(sign_in);
        let state = self.sign_in_state.clone();
        let remembered = self.remembered.clone();
        let root = self.root.clone();
        let slot = self.sign_in.clone();
        let generation = self.generation.clone();
        let mine = generation.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        let current = move || generation.load(std::sync::atomic::Ordering::SeqCst) == mine;
        tokio::spawn(async move {
            while let Some(event) = events.recv().await {
                if !current() {
                    break;
                }
                let next = match event {
                    SignInEvent::Qr(rows) => SignInState::Qr { rows },
                    SignInEvent::ApproveInApp => SignInState::Approve,
                    SignInEvent::CodeRequired {
                        email,
                        previous_wrong,
                    } => SignInState::Code {
                        email,
                        previous_wrong,
                    },
                    SignInEvent::SignedIn {
                        account,
                        owns_wallpaper_engine,
                    } => {
                        log::info!("Signed in to Steam as {account} (owns Wallpaper Engine: {owns_wallpaper_engine})");
                        let mut r = remembered.write().await;
                        *r = Remembered {
                            account: Some(account),
                            owns_wallpaper_engine: Some(owns_wallpaper_engine),
                            expired: false,
                        };
                        save_remembered(&root, &r);
                        slot.lock().await.take();
                        SignInState::Idle
                    }
                    SignInEvent::Failed(message) => {
                        log::warn!("Steam sign-in failed: {message}");
                        slot.lock().await.take();
                        SignInState::Failed {
                            message: friendly_error(&message),
                        }
                    }
                };
                *state.write().await = next;
            }
        });
        Ok(())
    }

    pub async fn send_code(&self, code: &str) -> Result<()> {
        let slot = self.sign_in.lock().await;
        slot.as_ref()
            .ok_or_else(|| anyhow!("No sign-in is waiting for a code"))?
            .send_code(code)
            .await?;
        *self.sign_in_state.write().await = SignInState::Connecting;
        Ok(())
    }

    pub async fn cancel_sign_in(&self) {
        self.generation
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if let Some(mut s) = self.sign_in.lock().await.take() {
            s.cancel();
        }
        *self.sign_in_state.write().await = SignInState::Idle;
    }

    /// Forget the saved session.
    pub async fn sign_out(&self) -> Result<()> {
        self.cancel_sign_in().await;
        self.dd()?.sign_out()?;
        self.remember(|r| *r = Remembered::default()).await;
        Ok(())
    }

    /// Download a Workshop item into Mural's folder. `progress` gets percent.
    pub async fn download_workshop_item(
        &self,
        workshop_id: &str,
        progress: Option<Box<dyn Fn(f32) + Send + Sync>>,
    ) -> Result<PathBuf> {
        let id: u64 = workshop_id
            .parse()
            .map_err(|_| anyhow!("Invalid Workshop id: {workshop_id}"))?;
        let account = self
            .account()
            .await
            .ok_or_else(|| anyhow!("Sign in to Steam in Settings to download wallpapers"))?;
        let dir = workshop_dir(&self.root).join(workshop_id);
        let _one = self.downloads.lock().await;
        log::info!("Downloading Workshop item {workshop_id} as {account}");
        match self
            .dd()?
            .download_workshop_item(&account, WALLPAPER_ENGINE_APP, id, &dir, progress)
            .await
        {
            Ok(()) => Ok(dir),
            Err(e) => {
                if e.to_string().contains("session expired") {
                    self.remember(|r| r.expired = true).await;
                }
                Err(e)
            }
        }
    }

    pub async fn wallpaper_engine_assets(&self) -> WallpaperEngineAssets {
        let found = wallpaper_engine_assets();
        let (progress, error) = self.we_install.read().await.clone();
        WallpaperEngineAssets {
            path: found.as_ref().map(|(p, _)| p.display().to_string()),
            source: found.map(|(_, s)| s.to_string()),
            managed_bytes: dir_size(&managed_wallpaper_engine_dir().join("assets")),
            progress,
            error,
        }
    }

    /// Download (or update) Wallpaper Engine's `assets` folder into Mural's
    /// folder: only those files (about 80 MB), not the Windows program. The
    /// account must own Wallpaper Engine. Returns when done.
    pub async fn install_wallpaper_engine_assets(&self) -> Result<()> {
        let account = self
            .account()
            .await
            .ok_or_else(|| anyhow!("Sign in to Steam first"))?;
        {
            let mut w = self.we_install.write().await;
            if w.0.is_some() {
                return Err(anyhow!(
                    "Wallpaper Engine assets are already being installed"
                ));
            }
            *w = (Some(0.0), None);
        }
        let _one = self.downloads.lock().await;
        let state = self.we_install.clone();
        let progress: Box<dyn Fn(f32) + Send + Sync> = Box::new(move |pct| {
            let state = state.clone();
            tokio::spawn(async move {
                let mut w = state.write().await;
                if w.0.is_some() {
                    w.0 = Some(pct);
                }
            });
        });
        let dir = managed_wallpaper_engine_dir();
        log::info!(
            "Installing Wallpaper Engine assets into {:?} as {account}",
            dir
        );
        let result = self
            .dd()?
            .download_app(
                &account,
                WALLPAPER_ENGINE_APP,
                "windows",
                &["^assets/"],
                &dir,
                Some(progress),
            )
            .await;
        let error = result.as_ref().err().map(|e| {
            let m = e.to_string();
            if m.contains("session expired") {
                m
            } else if m.contains("not available from this account") || m.contains("No subscription")
            {
                "This Steam account doesn't own Wallpaper Engine".to_string()
            } else {
                m
            }
        });
        if error
            .as_deref()
            .is_some_and(|m| m.contains("session expired"))
        {
            self.remember(|r| r.expired = true).await;
        }
        *self.we_install.write().await = (None, error.clone());
        match error {
            None => Ok(()),
            Some(e) => Err(anyhow!(e)),
        }
    }

    /// Delete Mural's copy of Wallpaper Engine's assets.
    pub async fn remove_wallpaper_engine_assets(&self) -> Result<()> {
        if self.we_install.read().await.0.is_some() {
            return Err(anyhow!("Wait for the install to finish"));
        }
        let dir = managed_wallpaper_engine_dir();
        if dir.exists() {
            std::fs::remove_dir_all(&dir)?;
        }
        Ok(())
    }

    /// Steam folders that may hold Workshop items: Mural's own first, then a
    /// desktop Steam client's (read-only).
    fn steam_dirs(&self) -> Vec<PathBuf> {
        let home = home();
        vec![
            self.root.clone(),
            home.join(".local/share/Steam"),
            home.join(".steam/steam"),
        ]
    }

    fn item_paths(&self, workshop_id: &str) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = Vec::new();
        for d in self.steam_dirs() {
            let p = workshop_dir(&d).join(workshop_id);
            // ~/.steam/steam is usually a link to ~/.local/share/Steam.
            let key = p.canonicalize().unwrap_or_else(|_| p.clone());
            if !out
                .iter()
                .any(|q| q.canonicalize().unwrap_or_else(|_| q.clone()) == key)
            {
                out.push(p);
            }
        }
        out
    }

    pub async fn is_item_downloaded(&self, workshop_id: &str) -> Result<bool> {
        Ok(self.item_paths(workshop_id).iter().any(|p| p.is_dir()))
    }

    pub async fn get_item_path(&self, workshop_id: &str) -> Result<PathBuf> {
        self.item_paths(workshop_id)
            .into_iter()
            .find(|p| p.is_dir())
            .ok_or_else(|| anyhow!("Workshop item not found locally: {workshop_id}"))
    }

    /// Workshop items downloaded by Mural or by a desktop Steam client.
    pub async fn list_downloaded_items(&self) -> Result<Vec<String>> {
        let mut items = Vec::new();
        for d in self.steam_dirs() {
            let Ok(entries) = std::fs::read_dir(workshop_dir(&d)) else {
                continue;
            };
            for e in entries.flatten() {
                if e.path().is_dir() {
                    if let Some(name) = e
                        .file_name()
                        .to_str()
                        .filter(|n| n.chars().all(|c| c.is_ascii_digit()))
                    {
                        items.push(name.to_string());
                    }
                }
            }
        }
        items.sort();
        items.dedup();
        Ok(items)
    }

    /// Delete an item's files. Only Mural's own copies can be deleted; a
    /// desktop Steam client manages its own. Returns how many were deleted.
    pub async fn delete_workshop_item(&self, workshop_id: &str) -> Result<u32> {
        let mut deleted = 0;
        for path in self
            .item_paths(workshop_id)
            .into_iter()
            .filter(|p| p.is_dir())
        {
            match std::fs::remove_dir_all(&path) {
                Ok(()) => {
                    log::info!("Deleted {:?}", path);
                    deleted += 1;
                }
                Err(e) => log::warn!("Could not delete {:?}: {}", path, e),
            }
        }
        Ok(deleted)
    }
}

impl Default for SteamSession {
    fn default() -> Self {
        Self::new()
    }
}

fn save_remembered(root: &Path, r: &Remembered) {
    let _ = std::fs::create_dir_all(root);
    if let Ok(json) = serde_json::to_vec_pretty(r) {
        let _ = std::fs::write(root.join("account.json"), json);
    }
}

/// DepotDownloader's last error line, in words for the sign-in screen.
fn friendly_error(message: &str) -> String {
    let m = message.to_ascii_lowercase();
    if m.contains("invalidpassword") {
        "Wrong account name or password".into()
    } else if m.contains("ratelimit") {
        "Too many attempts; wait a while and try again".into()
    } else if m.contains("expired") || m.contains("timeout") {
        "The sign-in timed out; try again".into()
    } else {
        message.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn items_are_found_in_murals_folder_and_listed_once() {
        let tmp = std::env::temp_dir().join(format!("mural-steam-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let s = SteamSession::with_root(tmp.clone(), None);
        std::fs::create_dir_all(workshop_dir(&tmp).join("123")).unwrap();
        std::fs::create_dir_all(workshop_dir(&tmp).join(".DepotDownloader")).unwrap();
        assert!(s.is_item_downloaded("123").await.unwrap());
        assert_eq!(
            s.get_item_path("123").await.unwrap(),
            workshop_dir(&tmp).join("123")
        );
        assert!(s
            .list_downloaded_items()
            .await
            .unwrap()
            .contains(&"123".to_string()));
        assert!(!s
            .list_downloaded_items()
            .await
            .unwrap()
            .iter()
            .any(|i| i.starts_with('.')));
        assert_eq!(s.delete_workshop_item("123").await.unwrap(), 1);
        assert!(!s.is_item_downloaded("123").await.unwrap());
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn downloads_need_a_signed_in_account() {
        let tmp = std::env::temp_dir().join(format!("mural-steam-dl-{}", std::process::id()));
        let s = SteamSession::with_root(tmp.clone(), None);
        let err = s
            .download_workshop_item("123", None)
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("Sign in to Steam"), "{err}");
        assert!(!s.status().await.available);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn an_expired_session_is_remembered_by_name() {
        let tmp = std::env::temp_dir().join(format!("mural-steam-exp-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        save_remembered(
            &tmp,
            &Remembered {
                account: Some("dills__".into()),
                owns_wallpaper_engine: Some(true),
                expired: false,
            },
        );
        // A program with no saved session: the remembered account has expired.
        let s = SteamSession::with_root(tmp.clone(), Some(PathBuf::from("/nonexistent")));
        let r = tokio::runtime::Runtime::new().unwrap().block_on(s.status());
        assert_eq!((r.account.as_deref(), r.expired), (Some("dills__"), true));
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
