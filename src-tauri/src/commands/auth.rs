//! Steam sign-in commands. See `steam::session` for how the account is kept.

use crate::steam::{SteamStatus, SteamSession};
use crate::AppState;
use steamcmd_rs::SignInMethod;
use tauri::State;

use super::CommandResultExt;

fn session<'a>(state: &'a State<'_, AppState>) -> &'a SteamSession {
    &state.steam_session
}

/// The account, its sign-in progress (QR rows, approve, code) and where
/// downloads go. Poll while signing in.
#[tauri::command]
pub async fn get_steam_status(state: State<'_, AppState>) -> Result<SteamStatus, String> {
    Ok(session(&state).status().await)
}

/// Start a QR sign-in; the code appears in `get_steam_status`.
#[tauri::command]
pub async fn steam_sign_in_qr(state: State<'_, AppState>) -> Result<(), String> {
    session(&state).start_sign_in(SignInMethod::Qr).await.map_cmd_err("Could not start Steam sign-in")
}

/// Sign in with a password, then approve in the Steam app, or with
/// `use_code`, type a Steam Guard code. The password is not kept.
#[tauri::command]
pub async fn steam_sign_in_password(
    account: String,
    password: String,
    use_code: bool,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let account = account.trim().to_string();
    if account.is_empty() || password.is_empty() {
        return Err("Enter your account name and password".into());
    }
    session(&state)
        .start_sign_in(SignInMethod::Password { account, password, use_code })
        .await
        .map_cmd_err("Could not start Steam sign-in")
}

#[tauri::command]
pub async fn steam_sign_in_code(code: String, state: State<'_, AppState>) -> Result<(), String> {
    session(&state).send_code(&code).await.map_cmd_err("Could not send the code")
}

#[tauri::command]
pub async fn steam_sign_in_cancel(state: State<'_, AppState>) -> Result<(), String> {
    session(&state).cancel_sign_in().await;
    Ok(())
}

/// Forget the saved session.
#[tauri::command]
pub async fn steam_sign_out(state: State<'_, AppState>) -> Result<(), String> {
    session(&state).sign_out().await.map_cmd_err("Could not sign out")
}
