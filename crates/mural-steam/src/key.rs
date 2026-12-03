//! The Steam Web API key: the system keyring, or `STEAM_API_KEY`.
//!
//! Steam's Workshop search (`IPublishedFileService/QueryFiles`) and item
//! details refuse requests without one, and a sign-in session can't stand in
//! for it: Steam answers `GenerateAccessTokenForApp` for a DepotDownloader
//! session with Access Denied. The key acts for the account that owns it, not
//! for whoever is signed in.

use anyhow::Result;
use keyring::Entry;

const KEYRING_SERVICE: &str = "mural";
const KEYRING_API_KEY: &str = "steam-api-key";

/// Where the key in use came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeySource {
    Keyring,
    Environment,
}

/// The key to use: the keyring's, else `STEAM_API_KEY`.
pub fn load() -> Option<(String, KeySource)> {
    stored().map(|k| (k, KeySource::Keyring)).or_else(|| {
        std::env::var("STEAM_API_KEY")
            .ok()
            .map(|k| k.trim().to_string())
            .filter(|k| !k.is_empty())
            .map(|k| (k, KeySource::Environment))
    })
}

fn entry() -> Result<Entry> {
    Ok(Entry::new(KEYRING_SERVICE, KEYRING_API_KEY)?)
}

/// The key saved in the keyring.
pub fn stored() -> Option<String> {
    entry().ok()?.get_password().ok().filter(|k| !k.is_empty())
}

pub fn store(key: &str) -> Result<()> {
    entry()?.set_password(key)?;
    log::info!("Steam API key stored in keyring");
    Ok(())
}

pub fn delete() -> Result<()> {
    match entry()?.delete_password() {
        Ok(()) | Err(keyring::Error::NoEntry) => {}
        Err(e) => return Err(e.into()),
    }
    log::info!("Steam API key deleted from keyring");
    Ok(())
}

/// What the UI may show of a key: its last four characters.
pub fn masked(key: &str) -> String {
    let tail: String = key
        .chars()
        .rev()
        .take(4)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    if key.chars().count() > 8 {
        format!("••••{tail}")
    } else {
        "••••".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masking_shows_only_the_last_four() {
        assert_eq!(masked("0123456789ABCDEF0123456789AB3F9A"), "••••3F9A");
        assert_eq!(masked("short"), "••••");
    }
}
