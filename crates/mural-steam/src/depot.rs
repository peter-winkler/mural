//! DepotDownloader backend: Steam sign-in and downloads without SteamCMD.
//!
//! [DepotDownloader](https://github.com/SteamRE/DepotDownloader) signs in the
//! way the Steam client does (scan a QR with the Steam app, or a password
//! followed by approving in the app or typing a Steam Guard code) and keeps a
//! revocable session token, never the password. Everything it writes goes
//! under one private state directory, so its account is independent of a
//! desktop Steam client.
//!
//! The program is driven through its console: piped input is read as plain
//! lines (the password, then a Steam Guard code), and its output is parsed
//! into [`SignInEvent`]s by [`OutputParser`].

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;

use anyhow::{bail, Context, Result};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{ChildStdin, Command};
use tokio::sync::{mpsc, oneshot, Mutex};

/// Wallpaper Engine's Steam app id.
pub const WALLPAPER_ENGINE_APP: u32 = 431960;
/// A small Wallpaper Engine depot: asking for its manifest at sign-in also
/// tells whether the account owns Wallpaper Engine.
const OWNERSHIP_DEPOT: u32 = 431966;

/// Something the person signing in needs to see or do.
#[derive(Debug, Clone, PartialEq)]
pub enum SignInEvent {
    /// A QR code to scan with the Steam app, as rows of modules (`true` is
    /// dark), without its quiet zone. Replaces any earlier code.
    Qr(Vec<Vec<bool>>),
    /// Waiting for the sign-in to be approved in the Steam app.
    ApproveInApp,
    /// A Steam Guard code is needed: from the authenticator app, or from the
    /// e-mail sent to `email`.
    CodeRequired {
        email: Option<String>,
        previous_wrong: bool,
    },
    /// Signed in; the session is saved.
    SignedIn {
        account: String,
        owns_wallpaper_engine: bool,
    },
    /// Sign-in ended without a session.
    Failed(String),
}

/// How to sign in.
#[derive(Debug, Clone)]
pub enum SignInMethod {
    Qr,
    /// `use_code` asks for a Steam Guard code instead of approval in the app.
    Password {
        account: String,
        password: String,
        use_code: bool,
    },
}

/// Turns DepotDownloader's console output into [`SignInEvent`]s.
#[derive(Debug, Default)]
pub struct OutputParser {
    pending: String,
    qr: Option<Vec<String>>,
    previous_wrong: bool,
    account: Option<String>,
    owns: Option<bool>,
    last_error: Option<String>,
    asked_password: bool,
}

const CODE_PROMPT: &str =
    "STEAM GUARD! Please enter your 2-factor auth code from your authenticator app: ";
const EMAIL_PROMPT: &str = "STEAM GUARD! Please enter the auth code sent to the email at ";

impl OutputParser {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed a chunk of output (stdout and stderr interleaved).
    pub fn feed(&mut self, chunk: &str) -> Vec<SignInEvent> {
        let mut events = Vec::new();
        self.pending.push_str(chunk);
        loop {
            // Code prompts end in ": " with no newline; take them whole.
            if let Some(i) = self.pending.find(CODE_PROMPT) {
                self.pending.replace_range(i..i + CODE_PROMPT.len(), "\n");
                events.push(self.code_required(None));
                continue;
            }
            if let Some(i) = self.pending.find(EMAIL_PROMPT) {
                let rest = &self.pending[i + EMAIL_PROMPT.len()..];
                if let Some(end) = rest.find(": ") {
                    let email = rest[..end].to_string();
                    self.pending
                        .replace_range(i..i + EMAIL_PROMPT.len() + end + 2, "\n");
                    events.push(self.code_required(Some(email)));
                    continue;
                }
            }
            let Some(nl) = self.pending.find('\n') else {
                break;
            };
            let line: String = self.pending.drain(..=nl).collect();
            self.line(line.trim_end_matches(['\n', '\r']), &mut events);
        }
        events
    }

    fn code_required(&mut self, email: Option<String>) -> SignInEvent {
        let previous_wrong = std::mem::take(&mut self.previous_wrong);
        SignInEvent::CodeRequired {
            email,
            previous_wrong,
        }
    }

    fn line(&mut self, line: &str, events: &mut Vec<SignInEvent>) {
        if let Some(rows) = self.qr.as_mut() {
            if line.chars().all(|c| c == '█' || c == ' ') {
                let blank = line.trim().is_empty();
                if blank && rows.iter().any(|r| !r.trim().is_empty()) {
                    let rows = self.qr.take().unwrap_or_default();
                    if let Some(m) = qr_matrix(&rows) {
                        events.push(SignInEvent::Qr(m));
                    }
                } else {
                    rows.push(line.to_string());
                }
                return;
            }
            self.qr = None;
        }
        if line.contains("sign in with this QR code:") {
            self.qr = Some(Vec::new());
        } else if line.contains("Use the Steam Mobile App to confirm your sign in") {
            events.push(SignInEvent::ApproveInApp);
        } else if line.contains("previous 2-factor auth code you have provided is incorrect") {
            self.previous_wrong = true;
        } else if let Some(rest) =
            line.strip_prefix("Success! Next time you can login with -username ")
        {
            self.account = rest.split_whitespace().next().map(str::to_string);
        } else if line.contains("is not available from this account") {
            self.owns = Some(false);
        } else if line.starts_with(&format!("Got depot key for {OWNERSHIP_DEPOT} result: OK"))
            || line.starts_with(&format!("Processing depot {OWNERSHIP_DEPOT}"))
        {
            self.owns.get_or_insert(true);
        } else if line.starts_with("Enter account password")
            || line.contains("Access token was rejected")
        {
            // No saved session, or Steam revoked it (DepotDownloader then
            // deletes the token itself).
            self.asked_password = true;
        } else if [
            "Failed",
            "Unable",
            "Error",
            "error",
            "InvalidPassword",
            "RateLimit",
            "AccessDenied",
        ]
        .iter()
        .any(|w| line.contains(w))
        {
            self.last_error = Some(line.trim().to_string());
        }
    }

    /// The outcome once the program has exited. `account` is the name signed
    /// in with a password (a QR sign-in reports its own).
    pub fn finish(&mut self, exited_ok: bool, account: Option<&str>) -> SignInEvent {
        let account = self.account.clone().or_else(|| account.map(str::to_string));
        match (account, self.owns) {
            // Not owning Wallpaper Engine fails the run, but the sign-in held.
            (Some(account), Some(false)) => SignInEvent::SignedIn {
                account,
                owns_wallpaper_engine: false,
            },
            (Some(account), _) if exited_ok => SignInEvent::SignedIn {
                account,
                owns_wallpaper_engine: true,
            },
            _ => SignInEvent::Failed(
                self.last_error
                    .clone()
                    .unwrap_or_else(|| "Steam sign-in did not complete".to_string()),
            ),
        }
    }

    /// Whether the saved session was missing or rejected: the program asked
    /// for a password, or reported its token as rejected.
    pub fn asked_password(&self) -> bool {
        self.asked_password
    }
}

/// The module grid of a QR printed as two `█` or two spaces per module,
/// without its quiet zone.
fn qr_matrix(rows: &[String]) -> Option<Vec<Vec<bool>>> {
    let grid: Vec<Vec<bool>> = rows
        .iter()
        .map(|r| {
            r.chars()
                .collect::<Vec<_>>()
                .chunks(2)
                .map(|p| p[0] == '█')
                .collect()
        })
        .collect();
    let dark_rows: Vec<usize> = (0..grid.len())
        .filter(|&y| grid[y].iter().any(|&d| d))
        .collect();
    let (top, bottom) = (*dark_rows.first()?, *dark_rows.last()?);
    let left = grid
        .iter()
        .filter_map(|r| r.iter().position(|&d| d))
        .min()?;
    let right = grid
        .iter()
        .filter_map(|r| r.iter().rposition(|&d| d))
        .max()?;
    let size = bottom - top + 1;
    if size < 21 || right - left + 1 != size {
        return None;
    }
    Some(
        grid[top..=bottom]
            .iter()
            .map(|r| {
                (left..=right)
                    .map(|x| r.get(x).copied().unwrap_or(false))
                    .collect()
            })
            .collect(),
    )
}

/// A sign-in in progress.
pub struct SignIn {
    pub events: mpsc::Receiver<SignInEvent>,
    stdin: Arc<Mutex<Option<ChildStdin>>>,
    cancel: Option<oneshot::Sender<()>>,
}

impl SignIn {
    /// Answer a [`SignInEvent::CodeRequired`].
    pub async fn send_code(&self, code: &str) -> Result<()> {
        let mut stdin = self.stdin.lock().await;
        let stdin = stdin.as_mut().context("sign-in has ended")?;
        stdin
            .write_all(format!("{}\n", code.trim()).as_bytes())
            .await?;
        stdin.flush().await?;
        Ok(())
    }

    /// Stop waiting; the program is killed and no session is saved.
    pub fn cancel(&mut self) {
        if let Some(tx) = self.cancel.take() {
            let _ = tx.send(());
        }
    }
}

/// Download progress, in percent.
pub type Progress = Box<dyn Fn(f32) + Send + Sync>;

/// DepotDownloader with one private state directory.
#[derive(Debug, Clone)]
pub struct DepotDownloader {
    program: PathBuf,
    state_dir: PathBuf,
}

impl DepotDownloader {
    pub fn new(program: impl Into<PathBuf>, state_dir: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            state_dir: state_dir.into(),
        }
    }

    /// The program: `$MURAL_DEPOTDOWNLOADER`, `/app/bin/DepotDownloader` (the
    /// Flatpak), then `DepotDownloader` on `PATH`.
    pub fn locate() -> Option<PathBuf> {
        if let Some(p) = std::env::var_os("MURAL_DEPOTDOWNLOADER").map(PathBuf::from) {
            return p.is_file().then_some(p);
        }
        let bundled = PathBuf::from("/app/bin/DepotDownloader");
        if bundled.is_file() {
            return Some(bundled);
        }
        std::env::var_os("PATH")?
            .to_str()?
            .split(':')
            .map(|d| Path::new(d).join("DepotDownloader"))
            .find(|p| p.is_file())
    }

    fn session_dir(&self) -> PathBuf {
        self.state_dir.join("session")
    }

    fn command(&self, args: &[String]) -> Result<Command> {
        let home = self.state_dir.join("home");
        std::fs::create_dir_all(&home)?;
        std::fs::create_dir_all(self.session_dir())?;
        let mut c = Command::new(&self.program);
        c.args(args)
            // The session lives in .NET isolated storage under XDG_DATA_HOME.
            .env("XDG_DATA_HOME", self.session_dir())
            .env("HOME", &home)
            .env("DOTNET_CLI_TELEMETRY_OPTOUT", "1")
            .current_dir(&home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        Ok(c)
    }

    /// Accounts with a saved session.
    pub fn saved_accounts(&self) -> Vec<String> {
        let mut out = Vec::new();
        for path in find_files(&self.session_dir(), "account.config") {
            if let Ok(bytes) = std::fs::read(&path) {
                out.extend(accounts_in_config(&bytes));
            }
        }
        out.sort();
        out.dedup();
        out
    }

    /// SteamIDs of the accounts with a saved session.
    pub fn saved_steam_ids(&self) -> Vec<(String, u64)> {
        let mut out = Vec::new();
        for path in find_files(&self.session_dir(), "account.config") {
            if let Ok(bytes) = std::fs::read(&path) {
                out.extend(steam_ids_in_config(&bytes));
            }
        }
        out.sort();
        out.dedup();
        out
    }

    /// Forget every saved session (sign out).
    pub fn sign_out(&self) -> Result<()> {
        let dir = self.session_dir().join("IsolatedStorage");
        if dir.exists() {
            std::fs::remove_dir_all(&dir)?;
        }
        Ok(())
    }

    /// Start signing in. Events arrive on [`SignIn::events`] and end with
    /// [`SignInEvent::SignedIn`] or [`SignInEvent::Failed`].
    pub async fn sign_in(&self, method: SignInMethod) -> Result<SignIn> {
        let scratch = self.state_dir.join("sign-in");
        let mut args: Vec<String> = vec![
            "-app".into(),
            WALLPAPER_ENGINE_APP.to_string(),
            "-depot".into(),
            OWNERSHIP_DEPOT.to_string(),
            "-manifest-only".into(),
            "-remember-password".into(),
            "-dir".into(),
            scratch.display().to_string(),
        ];
        let (account, password) = match &method {
            SignInMethod::Qr => {
                args.push("-qr".into());
                (None, None)
            }
            SignInMethod::Password {
                account,
                password,
                use_code,
            } => {
                args.extend(["-username".into(), account.clone()]);
                if *use_code {
                    args.push("-no-mobile".into());
                }
                (Some(account.clone()), Some(password.clone()))
            }
        };
        let mut child = self
            .command(&args)?
            .spawn()
            .context("could not start DepotDownloader")?;
        let mut stdin = child.stdin.take();
        let stdout = child.stdout.take().context("no stdout")?;
        let stderr = child.stderr.take().context("no stderr")?;
        if let (Some(pw), Some(stdin)) = (password, stdin.as_mut()) {
            // Piped input is read as a plain line; the pipe buffer holds it
            // until the prompt reads it.
            stdin.write_all(format!("{pw}\n").as_bytes()).await?;
            stdin.flush().await?;
        }
        let stdin = Arc::new(Mutex::new(stdin));
        let (tx, events) = mpsc::channel(32);
        let (cancel_tx, mut cancel_rx) = oneshot::channel::<()>();
        let (chunk_tx, mut chunk_rx) = mpsc::channel::<String>(64);
        for mut pipe in [
            Box::new(stdout) as Box<dyn tokio::io::AsyncRead + Unpin + Send>,
            Box::new(stderr),
        ] {
            let chunk_tx = chunk_tx.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                while let Ok(n) = pipe.read(&mut buf).await {
                    if n == 0
                        || chunk_tx
                            .send(String::from_utf8_lossy(&buf[..n]).into_owned())
                            .await
                            .is_err()
                    {
                        break;
                    }
                }
            });
        }
        drop(chunk_tx);
        let stdin_task = stdin.clone();
        tokio::spawn(async move {
            let mut parser = OutputParser::new();
            loop {
                tokio::select! {
                    chunk = chunk_rx.recv() => match chunk {
                        Some(c) => for e in parser.feed(&c) { let _ = tx.send(e).await; },
                        None => break,
                    },
                    _ = &mut cancel_rx => {
                        let _ = child.start_kill();
                        let _ = tx.send(SignInEvent::Failed("Sign-in cancelled".into())).await;
                        stdin_task.lock().await.take();
                        return;
                    }
                }
            }
            let ok = child.wait().await.map(|s| s.success()).unwrap_or(false);
            stdin_task.lock().await.take();
            let _ = tx.send(parser.finish(ok, account.as_deref())).await;
        });
        Ok(SignIn {
            events,
            stdin,
            cancel: Some(cancel_tx),
        })
    }

    async fn run_download(
        &self,
        account: &str,
        mut args: Vec<String>,
        progress: Option<Progress>,
    ) -> Result<()> {
        args.extend([
            "-username".into(),
            account.into(),
            "-remember-password".into(),
        ]);
        let mut child = self
            .command(&args)?
            .spawn()
            .context("could not start DepotDownloader")?;
        drop(child.stdin.take()); // no prompts: a missing session fails instead
        let mut out = child.stdout.take().context("no stdout")?;
        let mut err = child.stderr.take().context("no stderr")?;
        let err_task = tokio::spawn(async move {
            let mut s = String::new();
            let _ = err.read_to_string(&mut s).await;
            s
        });
        let mut parser = OutputParser::new();
        let mut text = String::new();
        let mut buf = [0u8; 8192];
        loop {
            let n = out.read(&mut buf).await?;
            if n == 0 {
                break;
            }
            let chunk = String::from_utf8_lossy(&buf[..n]).into_owned();
            parser.feed(&chunk);
            if parser.asked_password() {
                // It would wait for a password nobody will type.
                let _ = child.start_kill();
                break;
            }
            if let Some(p) = &progress {
                if let Some(pct) = last_percent(&chunk) {
                    p(pct);
                }
            }
            text.push_str(&chunk);
        }
        let status = child.wait().await?;
        let err = tokio::time::timeout(std::time::Duration::from_secs(5), err_task)
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default();
        parser.feed(&err);
        if parser.asked_password() {
            bail!("Steam session expired; sign in again");
        }
        if !status.success() {
            let last = text
                .lines()
                .chain(err.lines())
                .rev()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("");
            bail!("DepotDownloader failed: {}", last.trim());
        }
        Ok(())
    }

    /// Download a Workshop item's files into `dir`.
    pub async fn download_workshop_item(
        &self,
        account: &str,
        app_id: u32,
        published_file_id: u64,
        dir: &Path,
        progress: Option<Progress>,
    ) -> Result<()> {
        let args = vec![
            "-app".into(),
            app_id.to_string(),
            "-pubfile".into(),
            published_file_id.to_string(),
            "-dir".into(),
            dir.display().to_string(),
        ];
        self.run_download(account, args, progress).await
    }

    /// Download an app's files for `os` into `dir`, only those matching one
    /// of `file_regexes` when any are given.
    pub async fn download_app(
        &self,
        account: &str,
        app_id: u32,
        os: &str,
        file_regexes: &[&str],
        dir: &Path,
        progress: Option<Progress>,
    ) -> Result<()> {
        let mut args = vec![
            "-app".into(),
            app_id.to_string(),
            "-os".into(),
            os.into(),
            "-dir".into(),
            dir.display().to_string(),
        ];
        if !file_regexes.is_empty() {
            let list = self.state_dir.join(format!("filelist-{app_id}.txt"));
            let body: String = file_regexes
                .iter()
                .map(|r| format!("regex:{r}\n"))
                .collect();
            std::fs::write(&list, body)?;
            args.extend(["-filelist".into(), list.display().to_string()]);
        }
        self.run_download(account, args, progress).await
    }
}

/// The last "NN.NN%" in a chunk of download output.
fn last_percent(chunk: &str) -> Option<f32> {
    chunk.lines().rev().find_map(|l| {
        l.trim_start()
            .split_once('%')
            .and_then(|(n, _)| n.trim().parse().ok())
    })
}

fn find_files(dir: &Path, name: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            out.extend(find_files(&p, name));
        } else if p.file_name().is_some_and(|n| n == name) {
            out.push(p);
        }
    }
    out
}

/// Account names with a login token in DepotDownloader's `account.config`
/// (raw deflate around protobuf; tokens are `map<string, string>` entries).
pub fn accounts_in_config(bytes: &[u8]) -> Vec<String> {
    tokens_in_config(bytes)
        .into_iter()
        .map(|(name, _)| name)
        .collect()
}

/// (account name, SteamID) for each saved login token. The SteamID is the
/// token's `sub` claim, read locally; the token itself never leaves here.
pub fn steam_ids_in_config(bytes: &[u8]) -> Vec<(String, u64)> {
    tokens_in_config(bytes)
        .into_iter()
        .filter_map(|(name, token)| Some((name, token_subject(&token)?)))
        .collect()
}

fn tokens_in_config(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut data = Vec::new();
    if flate2::read::DeflateDecoder::new(bytes)
        .read_to_end(&mut data)
        .is_err()
    {
        return Vec::new();
    }
    let mut out = Vec::new();
    map_entries(&data, &mut out);
    out
}

/// The `sub` claim of a JWT (Steam's SteamID64), without checking it.
fn token_subject(token: &[u8]) -> Option<u64> {
    let payload = token.split(|&b| b == b'.').nth(1)?;
    let json: serde_json::Value = serde_json::from_slice(&base64url(payload)?).ok()?;
    json.get("sub")?.as_str()?.parse().ok()
}

fn base64url(s: &[u8]) -> Option<Vec<u8>> {
    let val = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            _ => return None,
        } as u32)
    };
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0);
    for &c in s.iter().filter(|&&c| c != b'=') {
        acc = (acc << 6) | val(c)?;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

fn varint(b: &[u8], i: &mut usize) -> Option<u64> {
    let mut v = 0u64;
    for shift in (0..64).step_by(7) {
        let byte = *b.get(*i)?;
        *i += 1;
        v |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Some(v);
        }
    }
    None
}

/// Fields of one protobuf message: (field number, wire type, bytes if
/// length-delimited). `None` when it doesn't parse as a message.
fn fields(b: &[u8]) -> Option<Vec<(u64, &[u8])>> {
    let mut i = 0;
    let mut out = Vec::new();
    while i < b.len() {
        let key = varint(b, &mut i)?;
        match key & 7 {
            0 => {
                varint(b, &mut i)?;
            }
            1 => i += 8,
            5 => i += 4,
            2 => {
                let len = varint(b, &mut i)? as usize;
                let end = i.checked_add(len).filter(|&e| e <= b.len())?;
                out.push((key >> 3, &b[i..end]));
                i = end;
            }
            _ => return None,
        }
    }
    (i == b.len()).then_some(out)
}

fn map_entries(b: &[u8], out: &mut Vec<(String, Vec<u8>)>) {
    let Some(fs) = fields(b) else { return };
    for (_, body) in fs {
        if let Some(inner) = fields(body) {
            let key = inner.iter().find(|(n, _)| *n == 1).map(|(_, v)| *v);
            let value = inner.iter().find(|(n, _)| *n == 2).map(|(_, v)| *v);
            if let (Some(k), Some(v)) = (key, value) {
                if v.starts_with(b"eyA") || v.starts_with(b"eyJ") {
                    if let Ok(name) = std::str::from_utf8(k) {
                        out.push((name.to_string(), v.to_vec()));
                        continue;
                    }
                }
            }
            map_entries(body, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A QR drawn the way DepotDownloader prints it: 4 blank rows and 4
    /// columns of quiet zone, two characters per module.
    fn printed_qr(size: usize) -> (String, Vec<Vec<bool>>) {
        let m: Vec<Vec<bool>> = (0..size)
            .map(|y| {
                (0..size)
                    .map(|x| {
                        x == 0
                            || y == 0
                            || x == size - 1
                            || y == size - 1
                            || (x * 7 + y * 3) % 5 == 0
                    })
                    .collect()
            })
            .collect();
        let w = (size + 8) * 2;
        let mut s = String::new();
        for _ in 0..4 {
            s += &" ".repeat(w);
            s += "\n";
        }
        for row in &m {
            s += "        ";
            for &d in row {
                s += if d { "██" } else { "  " };
            }
            s += "        \n";
        }
        for _ in 0..4 {
            s += &" ".repeat(w);
            s += "\n";
        }
        (s, m)
    }

    #[test]
    fn qr_codes_are_read_and_refreshed() {
        let (a, ma) = printed_qr(29);
        let (b, mb) = printed_qr(25);
        let mut p = OutputParser::new();
        let mut ev = p.feed("Connecting to Steam3... Done!\nLogging in with QR code...\nUse the Steam Mobile App to sign in with this QR code:\n");
        // Split mid-row: events wait for the end of the code.
        let (a1, a2) = a.split_at(a.len() / 2);
        ev.extend(p.feed(a1));
        assert!(ev.is_empty());
        ev.extend(p.feed(a2));
        ev.extend(p.feed(
            "The QR code has changed:\nUse the Steam Mobile App to sign in with this QR code:\n",
        ));
        ev.extend(p.feed(&b));
        assert_eq!(ev, vec![SignInEvent::Qr(ma), SignInEvent::Qr(mb)]);
        p.feed("Success! Next time you can login with -username dills__ -remember-password instead of -qr.\n Done!\n");
        p.feed("Got depot key for 431966 result: OK\n");
        assert_eq!(
            p.finish(true, None),
            SignInEvent::SignedIn {
                account: "dills__".into(),
                owns_wallpaper_engine: true
            }
        );
    }

    #[test]
    fn steam_guard_prompts_arrive_without_a_newline() {
        let mut p = OutputParser::new();
        assert_eq!(p.feed("Enter account password for \"x\": \n"), vec![]);
        assert_eq!(
            p.feed("STEAM GUARD! Use the Steam Mobile App to confirm your sign in...\n"),
            vec![SignInEvent::ApproveInApp]
        );
        assert_eq!(
            p.feed("STEAM GUARD! Please enter your 2-factor auth code from your "),
            vec![]
        );
        assert_eq!(
            p.feed("authenticator app: "),
            vec![SignInEvent::CodeRequired {
                email: None,
                previous_wrong: false
            }]
        );
        p.feed("The previous 2-factor auth code you have provided is incorrect.\n");
        assert_eq!(
            p.feed("STEAM GUARD! Please enter the auth code sent to the email at p***@x.com: "),
            vec![SignInEvent::CodeRequired {
                email: Some("p***@x.com".into()),
                previous_wrong: true
            }]
        );
    }

    #[test]
    fn a_revoked_session_reads_as_expired() {
        let mut p = OutputParser::new();
        p.feed("Logging 'dills__' into Steam3...\nDisconnected from Steam\nAccess token was rejected (AccessDenied).\n");
        assert!(p.asked_password());
    }

    #[test]
    fn a_sign_in_without_wallpaper_engine_still_holds() {
        let mut p = OutputParser::new();
        p.feed("App 431960 (Wallpaper Engine) is not available from this account.\n");
        assert_eq!(
            p.finish(false, Some("alt")),
            SignInEvent::SignedIn {
                account: "alt".into(),
                owns_wallpaper_engine: false
            }
        );
        let mut p = OutputParser::new();
        p.feed("Failed to authenticate with Steam: InvalidPassword\n");
        assert_eq!(
            p.finish(false, Some("alt")),
            SignInEvent::Failed("Failed to authenticate with Steam: InvalidPassword".into())
        );
    }

    #[test]
    fn saved_accounts_are_read_from_account_config() {
        use std::io::Write;
        fn ld(field: u64, body: &[u8]) -> Vec<u8> {
            let mut v = vec![(field << 3 | 2) as u8, body.len() as u8];
            v.extend_from_slice(body);
            v
        }
        let entry = [ld(1, b"dills__"), ld(2, b"eyAidHlwIjoi.x.y")].concat();
        let msg = [ld(1, b"sentry"), ld(3, &entry)].concat();
        let mut enc =
            flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        enc.write_all(&msg).unwrap();
        assert_eq!(
            accounts_in_config(&enc.finish().unwrap()),
            vec!["dills__".to_string()]
        );
        assert!(accounts_in_config(b"not deflate").is_empty());
    }

    #[test]
    fn the_steam_id_is_the_tokens_subject() {
        use std::io::Write;
        fn ld(field: u64, body: &[u8]) -> Vec<u8> {
            let mut v = vec![(field << 3 | 2) as u8, body.len() as u8];
            v.extend_from_slice(body);
            v
        }
        // {"typ":"JWT"} . {"iss":"steam","sub":"76561197960287930"} . sig
        let token =
            b"eyJ0eXAiOiJKV1QifQ.eyJpc3MiOiJzdGVhbSIsInN1YiI6Ijc2NTYxMTk3OTYwMjg3OTMwIn0.c2ln";
        assert_eq!(token_subject(token), Some(76561197960287930));
        let entry = [ld(1, b"gaben"), ld(2, token)].concat();
        let mut enc =
            flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        enc.write_all(&ld(3, &entry)).unwrap();
        assert_eq!(
            steam_ids_in_config(&enc.finish().unwrap()),
            vec![("gaben".to_string(), 76561197960287930)]
        );
        assert_eq!(token_subject(b"eyJ0eXAiOiJKV1QifQ.!!!.x"), None);
    }

    #[test]
    fn download_progress_is_the_last_percentage() {
        assert_eq!(
            last_percent(" 12.50% project.json\n 40.00% scene.pkg\n"),
            Some(40.0)
        );
        assert_eq!(last_percent("Downloading depot 431960\n"), None);
    }
}
