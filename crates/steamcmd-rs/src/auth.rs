use anyhow::{anyhow, Result};
use std::time::Duration;

use crate::output::AuthState;
use crate::session::{AuthResult, Session};

/// Authentication manager
pub struct Authenticator {
    authenticated: bool,
    anonymous: bool,
}

impl Authenticator {
    /// Create a new authenticator
    pub fn new() -> Self {
        Self {
            authenticated: false,
            anonymous: false,
        }
    }

    /// Login anonymously (for public content that doesn't require authentication)
    ///
    /// Many dedicated game servers and some workshop content can be downloaded
    /// without a Steam account.
    pub async fn login_anonymous(&mut self, session: &mut Session) -> Result<()> {
        log::info!("Attempting anonymous login");
        session.send_command("login anonymous").await?;

        let success = session
            .wait_for_auth_state(AuthState::LoginSuccess, Duration::from_secs(30))
            .await?;

        if success {
            log::info!("✓ Anonymous login successful");
            self.authenticated = true;
            self.anonymous = true;
            Ok(())
        } else {
            Err(anyhow!("Anonymous login failed"))
        }
    }

    /// Check if logged in anonymously
    pub fn is_anonymous(&self) -> bool {
        self.anonymous
    }

    /// Attempt authentication with SteamCMD
    ///
    /// # CRITICAL: How SteamCMD credential caching works
    ///
    /// **DO NOT send `login username password` directly - this ALWAYS re-authenticates
    /// and requires Steam Guard approval every time!**
    ///
    /// The correct flow is:
    /// 1. Send `login username` (NO password) - this uses cached credentials
    /// 2. If SteamCMD prompts for password, send ONLY the password (not a new login command)
    /// 3. If Steam Guard is required, wait for mobile approval
    ///
    /// Cached credentials are stored after a successful Steam Guard approval and allow
    /// future logins without 2FA. Sending password with the login command bypasses this cache.
    ///
    /// # Arguments
    /// * `session` - Active SteamCMD session
    /// * `username` - Steam username
    /// * `password` - Steam password
    /// * `two_factor` - Optional 2FA code
    ///
    /// # Returns
    /// Ok(()) if authentication succeeds, Err if it fails
    pub async fn authenticate(
        &mut self,
        session: &mut Session,
        username: &str,
        password: &str,
        two_factor: Option<&str>,
    ) -> Result<()> {
        log::info!("Starting authentication for user: {}", username);

        // IMPORTANT: Send login with ONLY username first to use cached credentials
        // Sending password here would bypass the credential cache!
        log::info!("Attempting login with cached credentials (login {} only)", username);
        session.send_command(&format!("login {}", username)).await?;

        // Wait for either success (cached creds worked) or password prompt
        let result = session
            .wait_for_auth_state_or_password_prompt(Duration::from_secs(15))
            .await?;

        match result {
            AuthResult::Success => {
                log::info!("✓ Authentication successful using cached credentials");
                self.authenticated = true;
                return Ok(());
            }
            AuthResult::PasswordRequired => {
                log::info!("Cached credentials not available, sending password...");

                // Send ONLY the password (not a new login command!)
                if let Some(code) = two_factor {
                    // If 2FA code provided, send password then code
                    session.send_command(password).await?;
                    tokio::time::sleep(Duration::from_millis(500)).await;
                    session.send_command(code).await?;
                } else {
                    session.send_command(password).await?;
                }
            }
            AuthResult::Failed(reason) => {
                log::error!("Authentication failed: {}", reason);
                return Err(anyhow!("Authentication failed: {}", reason));
            }
        }

        // Wait for login to complete (may require Steam Guard approval on mobile)
        log::info!("Waiting for authentication (Steam Guard approval may be required)...");
        let success = session
            .wait_for_auth_state(AuthState::LoginSuccess, Duration::from_secs(90))
            .await?;

        if success {
            log::info!("✓ Authentication successful");
            self.authenticated = true;
            Ok(())
        } else {
            log::error!("✗ Authentication failed - no success state detected");
            Err(anyhow!(
                "Authentication failed. Please check credentials and Steam Guard approval."
            ))
        }
    }

    /// Check if currently authenticated
    pub fn is_authenticated(&self) -> bool {
        self.authenticated
    }

    /// Mark as unauthenticated (e.g., after session ends)
    pub fn clear(&mut self) {
        self.authenticated = false;
        self.anonymous = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_authenticator_state() {
        let mut auth = Authenticator::new();
        assert!(!auth.is_authenticated());

        auth.authenticated = true;
        assert!(auth.is_authenticated());

        auth.clear();
        assert!(!auth.is_authenticated());
    }
}
