//! Minimal HTTP file server for video preview in the creator panel.
//!
//! webkit2gtk cannot stream video via the `asset://` custom protocol (returns
//! MEDIA_ERR_SRC_NOT_SUPPORTED) and blocks fetch() to custom URI schemes.
//! A plain `http://127.0.0.1:{port}/file?path=...` endpoint sidesteps both
//! issues: webkit2gtk streams HTTP natively with full Range request support.

use include_dir::{include_dir, Dir};
use std::path::{Path, PathBuf};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// Embedded frontend assets (built `dist/` directory).
static FRONTEND: Dir<'static> = include_dir!("$CARGO_MANIFEST_DIR/../dist");

/// Preferred port. The frontend is served from here, and the web view keys
/// localStorage by origin, so a port that changed every launch lost every saved
/// UI setting (sidebar state, pinned Discover rows, genre taste) on restart.
pub const PREFERRED_PORT: u16 = 47_831;

/// Start the server on [`PREFERRED_PORT`] (a random port if it is taken) and
/// return the port. Spawns a background task; never blocks.
pub async fn start() -> u16 {
    let listener = match TcpListener::bind(("127.0.0.1", PREFERRED_PORT)).await {
        Ok(l) => l,
        Err(e) => {
            log::warn!("Port {PREFERRED_PORT} is taken ({e}); UI settings will not persist this session");
            TcpListener::bind("127.0.0.1:0")
                .await
                .expect("preview server: failed to bind")
        }
    };
    let port = listener.local_addr().unwrap().port();

    tokio::spawn(async move {
        loop {
            if let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(handle(stream));
            }
        }
    });

    log::info!("Preview file server listening on http://127.0.0.1:{port}");
    port
}

async fn handle(mut stream: tokio::net::TcpStream) {
    if let Err(e) = serve(&mut stream).await {
        log::debug!("Preview server: {e}");
    }
}

async fn serve(stream: &mut tokio::net::TcpStream) -> anyhow::Result<()> {
    // Read request headers (≤ 8 KiB, more than enough for a local request).
    let mut buf = vec![0u8; 8192];
    let n = stream.read(&mut buf).await?;
    let request = std::str::from_utf8(&buf[..n]).unwrap_or("");

    // Parse first line: "GET <url> HTTP/1.1"
    let first_line = request.lines().next().unwrap_or("");
    let url = first_line.splitn(3, ' ').nth(1).unwrap_or("");

    // Route: /  and  /assets/...  → serve embedded frontend (dist/).
    // This lets us load the Mural UI via plain HTTP, sidestepping webkit2gtk's
    // unreliable handling of the tauri:// custom URI scheme.
    let url_path = url.splitn(2, '?').next().unwrap_or(url);
    let asset_path = if url_path == "/" || url_path.is_empty() {
        "index.html"
    } else {
        url_path.trim_start_matches('/')
    };
    if !asset_path.starts_with("serve/") && !asset_path.starts_with("file") {
        if let Some(file) = FRONTEND.get_file(asset_path) {
            let mime = mime_type(Path::new(asset_path));
            let bytes = file.contents();
            let header = format!(
                "HTTP/1.1 200 OK\r\n\
                 Content-Type: {mime}\r\n\
                 Content-Length: {}\r\n\
                 Cache-Control: no-cache\r\n\
                 Access-Control-Allow-Origin: *\r\n\
                 Connection: close\r\n\
                 \r\n",
                bytes.len()
            );
            stream.write_all(header.as_bytes()).await?;
            stream.write_all(bytes).await?;
            return Ok(());
        } else if asset_path != "index.html" {
            // SPA fallback: unknown paths get index.html for client-side routing.
            if let Some(file) = FRONTEND.get_file("index.html") {
                let bytes = file.contents();
                let header = format!(
                    "HTTP/1.1 200 OK\r\n\
                     Content-Type: text/html; charset=utf-8\r\n\
                     Content-Length: {}\r\n\
                     Cache-Control: no-cache\r\n\
                     Access-Control-Allow-Origin: *\r\n\
                     Connection: close\r\n\
                     \r\n",
                    bytes.len()
                );
                stream.write_all(header.as_bytes()).await?;
                stream.write_all(bytes).await?;
                return Ok(());
            }
        }
    }

    // Route: /serve/<absolute-fs-path>  (used for web wallpaper preview —
    // the path is kept as literal URL segments so relative resource loads work)
    let path = if let Some(rest) = url.strip_prefix("/serve/") {
        // rest is the absolute path without leading /; re-add it.
        // Strip any query string that the browser may append.
        let rest = rest.splitn(2, '?').next().unwrap_or(rest);
        PathBuf::from(format!("/{rest}"))
    } else {
        // Legacy route: /file?path=<urlencoded-path>
        let Some(qs_start) = url.find("?path=") else {
            write_status(stream, 404).await?;
            return Ok(());
        };
        let encoded_path = &url[qs_start + 6..];
        let path_str = urlencoding::decode(encoded_path)?.into_owned();
        PathBuf::from(&path_str)
    };

    // Security: restrict to user data directories.
    if !is_allowed(&path) {
        write_status(stream, 403).await?;
        return Ok(());
    }

    let metadata = tokio::fs::metadata(&path).await?;
    let file_size = metadata.len();
    let mime = mime_type(&path);

    // HTML files: inject the Mural bridge script and return early (no range needed).
    if mime.starts_with("text/html") {
        let html = tokio::fs::read_to_string(&path).await?;
        let injected = inject_mural_bridge(&html).into_bytes();
        let header = format!(
            "HTTP/1.1 200 OK\r\n\
             Content-Type: {mime}\r\n\
             Content-Length: {}\r\n\
             Access-Control-Allow-Origin: *\r\n\
             Connection: close\r\n\
             \r\n",
            injected.len()
        );
        stream.write_all(header.as_bytes()).await?;
        stream.write_all(&injected).await?;
        return Ok(());
    }

    // Parse Range header (e.g. "Range: bytes=0-" or "Range: bytes=0-1048575")
    let range_header = request
        .lines()
        .find(|l| l.to_lowercase().starts_with("range:"))
        .and_then(|l| l.splitn(2, ':').nth(1))
        .map(str::trim);

    let range = range_header.and_then(parse_range);

    let mut file = tokio::fs::File::open(&path).await?;

    if let Some((start, end_opt)) = range {
        let end = end_opt
            .unwrap_or(file_size.saturating_sub(1))
            .min(file_size.saturating_sub(1));
        if start > end {
            write_status(stream, 416).await?;
            return Ok(());
        }
        let length = end - start + 1;
        file.seek(std::io::SeekFrom::Start(start)).await?;
        let header = format!(
            "HTTP/1.1 206 Partial Content\r\n\
             Content-Type: {mime}\r\n\
             Content-Length: {length}\r\n\
             Content-Range: bytes {start}-{end}/{file_size}\r\n\
             Accept-Ranges: bytes\r\n\
             Access-Control-Allow-Origin: *\r\n\
             Connection: close\r\n\
             \r\n"
        );
        stream.write_all(header.as_bytes()).await?;
        pipe_bytes(stream, &mut file, length).await?;
    } else {
        let cache = if is_cached_thumbnail(&path) {
            "Cache-Control: max-age=31536000, immutable\r\n"
        } else {
            ""
        };
        let header = format!(
            "HTTP/1.1 200 OK\r\n\
             Content-Type: {mime}\r\n\
             Content-Length: {file_size}\r\n\
             Accept-Ranges: bytes\r\n\
             {cache}\
             Access-Control-Allow-Origin: *\r\n\
             Connection: close\r\n\
             \r\n"
        );
        stream.write_all(header.as_bytes()).await?;
        pipe_bytes(stream, &mut file, file_size).await?;
    }

    Ok(())
}

/// Stream `limit` bytes from `file` into `stream`.
async fn pipe_bytes(
    stream: &mut tokio::net::TcpStream,
    file: &mut tokio::fs::File,
    limit: u64,
) -> anyhow::Result<()> {
    let mut remaining = limit;
    let mut buf = vec![0u8; 65536];
    while remaining > 0 {
        let to_read = (remaining as usize).min(buf.len());
        let n = file.read(&mut buf[..to_read]).await?;
        if n == 0 {
            break;
        }
        stream.write_all(&buf[..n]).await?;
        remaining -= n as u64;
    }
    Ok(())
}

async fn write_status(stream: &mut tokio::net::TcpStream, code: u16) -> anyhow::Result<()> {
    let msg = match code {
        403 => "403 Forbidden",
        404 => "404 Not Found",
        416 => "416 Range Not Satisfiable",
        _ => "400 Bad Request",
    };
    stream
        .write_all(format!("HTTP/1.1 {msg}\r\nContent-Length: 0\r\n\r\n").as_bytes())
        .await?;
    Ok(())
}

/// A Library thumbnail from the preview cache: its picture never changes, so
/// the web view may keep it instead of re-reading it on every scroll.
fn is_cached_thumbnail(path: &Path) -> bool {
    static DIR: once_cell::sync::Lazy<Option<PathBuf>> =
        once_cell::sync::Lazy::new(crate::commands::preview_cache_dir);
    DIR.as_deref().is_some_and(|dir| path.parent() == Some(dir))
}

fn is_allowed(path: &Path) -> bool {
    let s = path.to_string_lossy();
    s.starts_with("/home/") || s.starts_with("/tmp/") || s.starts_with("/run/user/")
}

fn mime_type(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .as_deref()
    {
        // Video
        Some("mp4") => "video/mp4",
        Some("webm") => "video/webm",
        Some("mkv") => "video/x-matroska",
        Some("mov") => "video/quicktime",
        Some("avi") => "video/x-msvideo",
        Some("ogv") => "video/ogg",
        // Web
        Some("html") | Some("htm") => "text/html; charset=utf-8",
        Some("js") | Some("mjs") => "text/javascript",
        Some("css") => "text/css",
        Some("json") => "application/json",
        Some("wasm") => "application/wasm",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("woff") => "font/woff",
        Some("woff2") => "font/woff2",
        Some("ttf") => "font/ttf",
        _ => "application/octet-stream",
    }
}

/// Inject the Mural bridge script into an HTML document.
///
/// The bridge reads URL query params and forwards them to the standard
/// Wallpaper Engine web API (`window.wallpaperPropertyListener.applyUserProperties`)
/// so WE-compatible web wallpapers work without any source changes.
/// It also listens for `mural:params` postMessage for live inspector updates.
fn inject_mural_bridge(html: &str) -> String {
    // Minified bridge — self-contained IIFE.
    let bridge = concat!(
        "<script>",
        "(function(){",
        "var p={};",
        "new URLSearchParams(location.search).forEach(function(v,k){",
        "var n=parseFloat(v);",
        "p[k]={value:isNaN(n)?(v==='true'?true:v==='false'?false:v):n};",
        "});",
        "function a(){",
        "if(Object.keys(p).length",
        "&&window.wallpaperPropertyListener",
        "&&window.wallpaperPropertyListener.applyUserProperties)",
        "window.wallpaperPropertyListener.applyUserProperties(p);",
        "}",
        "if(document.readyState==='loading')",
        "{document.addEventListener('DOMContentLoaded',a);}",
        "else{a();}",
        "window.addEventListener('message',function(e){",
        "var d=e.data;",
        "if(d&&d.type==='mural:params'",
        "&&window.wallpaperPropertyListener",
        "&&window.wallpaperPropertyListener.applyUserProperties)",
        "window.wallpaperPropertyListener.applyUserProperties(d.params);",
        "});",
        "window.mural={params:p};",
        "})();",
        "</script>",
    );
    // Inject just before </head>; fall back to prepending.
    let lower = html.to_lowercase();
    if let Some(pos) = lower.find("</head>") {
        let mut s = html.to_string();
        s.insert_str(pos, bridge);
        s
    } else {
        format!("{bridge}{html}")
    }
}

/// Parse "bytes=START-END" or "bytes=START-". Returns (start, Option<end>).
fn parse_range(header: &str) -> Option<(u64, Option<u64>)> {
    let value = header.strip_prefix("bytes=")?;
    let mut parts = value.splitn(2, '-');
    let start: u64 = parts.next()?.trim().parse().ok()?;
    let end: Option<u64> = parts.next().and_then(|s| s.trim().parse().ok());
    Some((start, end))
}
