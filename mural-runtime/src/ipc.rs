//! Unix socket IPC server for mural-runtime.
//!
//! The main Mural app connects to this socket to send property updates,
//! audio data, and lifecycle commands.
//!
//! Protocol: newline-delimited JSON over a Unix domain socket.
//!
//! Requests (app → runtime):
//!   {"cmd":"set_property","name":"brightness","value":0.8}
//!   {"cmd":"set_audio","bass":0.3,"mid":0.5,"high":0.2,"amplitude":0.4,"bands":[...32 floats...]}
//!   {"cmd":"set_paused","paused":true}
//!   {"cmd":"reload"}
//!   {"cmd":"stop"}
//!   {"cmd":"ping"}
//!   {"cmd":"inhibit","reason":"gpu benchmark","ttl":600}
//!   {"cmd":"renew","token":"…","ttl":600}
//!   {"cmd":"uninhibit","token":"…"}
//!   {"cmd":"status"}
//!
//! Responses (runtime → app); `set_audio` gets none:
//!   {"ok":true}
//!   {"ok":false,"error":"description"}
//!   inhibit/renew: {"ok":true,"token":"…","expires_in":600}
//!   uninhibit:     {"ok":true}, or {"ok":false,"error":"unknown token"}
//!   status:        {"ok":true,"paused":true,"reasons":["manual","lease"],
//!                   "leases":[{"token":"…","reason":"…","expires_in":42}],
//!                   "wallpaper":"/path","output":"DP-1"|null,"pid":1234}

use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::Path;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};

// ── Protocol types ────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum IpcRequest {
    SetProperty {
        name: String,
        value: serde_json::Value,
    },
    SetAudio {
        bass: f32,
        mid: f32,
        high: f32,
        amplitude: f32,
        bands: Vec<f32>,
    },
    /// Pause or resume rendering (manual override, e.g. an external fullscreen
    /// watcher driving the socket instead of SIGUSR1/SIGUSR2).
    SetPaused {
        paused: bool,
    },
    Reload,
    Stop,
    Ping,
    /// Take a render-inhibit lease: rendering stays paused while any lease is
    /// live. `ttl` is in seconds; the lease ends by itself when it runs out.
    Inhibit {
        reason: String,
        ttl: u64,
    },
    /// Restart a live lease's TTL.
    Renew {
        token: String,
        ttl: u64,
    },
    /// Release a lease.
    Uninhibit {
        token: String,
    },
    /// Report the pause state, live leases and what this runtime shows.
    Status,
}

impl IpcRequest {
    /// Requests whose reply carries data from the GTK main thread, so they
    /// travel as an [`IpcCall`] and are acked only once answered.
    fn needs_reply(&self) -> bool {
        matches!(self, Self::Inhibit { .. } | Self::Renew { .. } | Self::Uninhibit { .. } | Self::Status)
    }
}

/// A request answered on the GTK main thread through `reply`.
pub struct IpcCall {
    pub request: IpcRequest,
    pub reply: tokio::sync::oneshot::Sender<IpcResponse>,
}

#[derive(Debug, Clone, Serialize)]
pub struct IpcResponse {
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    lease: Option<LeaseGrant>,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    status: Option<RuntimeStatus>,
}

/// Reply data for `inhibit` and `renew`.
#[derive(Debug, Clone, Serialize)]
pub struct LeaseGrant {
    pub token: String,
    pub expires_in: u64,
}

/// Reply data for `status`.
#[derive(Debug, Clone, Serialize)]
pub struct RuntimeStatus {
    /// Whether the page is actually paused (a reason holds and has been applied).
    pub paused: bool,
    /// Active pause reasons: "manual", "fullscreen", "battery", "lease".
    pub reasons: Vec<&'static str>,
    pub leases: Vec<crate::lease::LeaseInfo>,
    pub wallpaper: String,
    /// The connector the wallpaper was placed on, when one was requested and found.
    pub output: Option<String>,
    /// PID in the runtime's own pid namespace (a sandbox pid under Flatpak).
    pub pid: u32,
}

impl IpcResponse {
    pub fn ok() -> Self {
        Self { ok: true, error: None, lease: None, status: None }
    }
    pub fn err(msg: impl Into<String>) -> Self {
        Self { ok: false, error: Some(msg.into()), lease: None, status: None }
    }
    pub fn lease(grant: LeaseGrant) -> Self {
        Self { lease: Some(grant), ..Self::ok() }
    }
    pub fn status(status: RuntimeStatus) -> Self {
        Self { status: Some(status), ..Self::ok() }
    }
}

// ── Server ────────────────────────────────────────────────────────────────────

/// Start the IPC server. Sends received requests to `tx`, or to `call_tx` for
/// requests that need a data reply, and waits for `stop_rx`.
///
/// This is a blocking tokio task — call it with `tokio::spawn`.
pub async fn serve(
    socket_path: &Path,
    tx: glib::Sender<IpcRequest>,
    call_tx: glib::Sender<IpcCall>,
    mut stop_rx: tokio::sync::oneshot::Receiver<()>,
) -> Result<()> {
    // Remove stale socket from a previous run.
    let _ = std::fs::remove_file(socket_path);

    let listener = UnixListener::bind(socket_path)?;
    log::info!("[ipc] Listening on {}", socket_path.display());

    // Print the socket path to stdout so the spawning process can read it.
    println!("MURAL_SOCKET={}", socket_path.display());

    loop {
        tokio::select! {
            accept = listener.accept() => {
                match accept {
                    Ok((stream, _)) => {
                        tokio::spawn(handle_connection(stream, tx.clone(), call_tx.clone()));
                    }
                    Err(e) => log::warn!("[ipc] Accept error: {}", e),
                }
            }
            _ = &mut stop_rx => {
                log::info!("[ipc] Server shutting down");
                let _ = std::fs::remove_file(socket_path);
                break;
            }
        }
    }

    Ok(())
}

async fn handle_connection(stream: UnixStream, tx: glib::Sender<IpcRequest>, call_tx: glib::Sender<IpcCall>) {
    let (reader, mut writer) = stream.into_split();
    let mut lines = BufReader::new(reader).lines();

    while let Ok(Some(line)) = lines.next_line().await {
        let line = line.trim().to_owned();
        if line.is_empty() {
            continue;
        }

        let (response, skip_ack) = match serde_json::from_str::<IpcRequest>(&line) {
            Ok(req) => {
                // SetAudio is fire-and-forget at high frequency — skip the ack
                // to avoid round-trip latency on the persistent audio connection.
                let no_ack = matches!(req, IpcRequest::SetAudio { .. });
                let is_ping = matches!(req, IpcRequest::Ping);

                let resp = if req.needs_reply() {
                    let (reply, answer) = tokio::sync::oneshot::channel();
                    if call_tx.send(IpcCall { request: req, reply }).is_err() {
                        IpcResponse::err("Runtime channel closed")
                    } else {
                        answer.await.unwrap_or_else(|_| IpcResponse::err("Runtime channel closed"))
                    }
                } else if !is_ping {
                    if tx.send(req).is_err() {
                        IpcResponse::err("Runtime channel closed")
                    } else {
                        IpcResponse::ok()
                    }
                } else {
                    IpcResponse::ok()
                };
                (resp, no_ack)
            }
            Err(e) => (IpcResponse::err(format!("Parse error: {}", e)), false),
        };

        if !skip_ack {
            let mut json = serde_json::to_string(&response).unwrap();
            json.push('\n');
            if writer.write_all(json.as_bytes()).await.is_err() {
                break;
            }
        }
    }
}

// ── Client helpers (used by main app via Task #9) ─────────────────────────────

/// Send a command to a running mural-runtime over its socket.
#[allow(dead_code)]
pub async fn send_command(socket_path: &Path, request: &IpcRequest) -> Result<bool> {
    let mut stream = UnixStream::connect(socket_path).await?;
    let mut json = serde_json::to_string(request)?;
    json.push('\n');
    stream.write_all(json.as_bytes()).await?;

    let mut buf = String::new();
    BufReader::new(stream).read_line(&mut buf).await?;

    let resp: serde_json::Value = serde_json::from_str(buf.trim())?;
    Ok(resp["ok"].as_bool().unwrap_or(false))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_replies_are_unchanged() {
        assert_eq!(serde_json::to_string(&IpcResponse::ok()).unwrap(), r#"{"ok":true}"#);
        assert_eq!(serde_json::to_string(&IpcResponse::err("x")).unwrap(), r#"{"ok":false,"error":"x"}"#);
    }

    #[test]
    fn data_replies_flatten_into_the_response() {
        let grant = IpcResponse::lease(LeaseGrant { token: "ab".into(), expires_in: 60 });
        assert_eq!(serde_json::to_string(&grant).unwrap(), r#"{"ok":true,"token":"ab","expires_in":60}"#);
        let status = IpcResponse::status(RuntimeStatus {
            paused: true,
            reasons: vec!["manual", "lease"],
            leases: vec![],
            wallpaper: "/w".into(),
            output: None,
            pid: 7,
        });
        assert_eq!(
            serde_json::to_string(&status).unwrap(),
            r#"{"ok":true,"paused":true,"reasons":["manual","lease"],"leases":[],"wallpaper":"/w","output":null,"pid":7}"#
        );
    }

    #[test]
    fn lease_commands_parse_and_need_replies() {
        let req: IpcRequest = serde_json::from_str(r#"{"cmd":"inhibit","reason":"bench","ttl":30}"#).unwrap();
        assert!(matches!(&req, IpcRequest::Inhibit { reason, ttl: 30 } if reason == "bench"));
        assert!(req.needs_reply());
        assert!(serde_json::from_str::<IpcRequest>(r#"{"cmd":"inhibit","reason":"bench"}"#).is_err(), "ttl is required");
        assert!(serde_json::from_str::<IpcRequest>(r#"{"cmd":"status"}"#).unwrap().needs_reply());
        assert!(!serde_json::from_str::<IpcRequest>(r#"{"cmd":"set_paused","paused":true}"#).unwrap().needs_reply());
    }
}
