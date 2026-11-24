use anyhow::{Context, Result};
use keyring::Entry;

const SERVICE_NAME: &str = "steamcmd-rs";
const USERNAME_KEY: &str = "steam_username";
const PASSWORD_KEY: &str = "steam_password";

/// Manages secure credential storage using the system keyring
pub struct CredentialManager {
    username_entry: Entry,
    password_entry: Entry,
}

impl CredentialManager {
    /// Create a new credential manager
    pub fn new() -> Result<Self> {
        let username_entry = Entry::new(SERVICE_NAME, USERNAME_KEY)
            .context("Failed to create username keyring entry")?;
        let password_entry = Entry::new(SERVICE_NAME, PASSWORD_KEY)
            .context("Failed to create password keyring entry")?;

        Ok(Self {
            username_entry,
            password_entry,
        })
    }

    /// Store credentials in the system keyring
    pub fn store(&self, username: &str, password: &str) -> Result<()> {
        self.username_entry
            .set_password(username)
            .context("Failed to store username")?;

        self.password_entry
            .set_password(password)
            .context("Failed to store password")?;

        log::info!("Credentials stored securely in system keyring");
        Ok(())
    }

    /// Retrieve credentials from the system keyring
    pub fn retrieve(&self) -> Result<(String, String)> {
        let username = self
            .username_entry
            .get_password()
            .context("Failed to retrieve username from keyring")?;

        let password = self
            .password_entry
            .get_password()
            .context("Failed to retrieve password from keyring")?;

        Ok((username, password))
    }

    /// Check if credentials are stored
    pub fn has_credentials(&self) -> bool {
        self.username_entry.get_password().is_ok()
            && self.password_entry.get_password().is_ok()
    }

    /// Delete stored credentials
    pub fn delete(&self) -> Result<()> {
        let _ = self.username_entry.delete_password();
        let _ = self.password_entry.delete_password();
        log::info!("Credentials deleted from system keyring");
        Ok(())
    }
}
