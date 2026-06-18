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
//!   {"cmd":"reload"}
//!   {"cmd":"stop"}
//!   {"cmd":"ping"}
//!
//! Responses (runtime → app):
//!   {"ok":true}
//!   {"ok":false,"error":"description"}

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
}

#[derive(Debug, Clone, Serialize)]
struct IpcResponse {
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

impl IpcResponse {
    fn ok() -> Self {
        Self { ok: true, error: None }
    }
    fn err(msg: impl Into<String>) -> Self {
        Self { ok: false, error: Some(msg.into()) }
    }
}

// ── Server ────────────────────────────────────────────────────────────────────

/// Start the IPC server. Sends received requests to `tx` and waits for `stop_rx`.
///
/// This is a blocking tokio task — call it with `tokio::spawn`.
pub async fn serve(
    socket_path: &Path,
    tx: glib::Sender<IpcRequest>,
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
                        let tx = tx.clone();
                        tokio::spawn(handle_connection(stream, tx));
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

async fn handle_connection(stream: UnixStream, tx: glib::Sender<IpcRequest>) {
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

                let resp = if !is_ping {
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
