//! Loopback HTTP for a wallpaper's media files.
//!
//! WebKitGTK's GStreamer player only loads `http(s)`, `file`, `blob` and
//! `data` URLs (webkit.org bugs 301092 and 328909), so a `<video>` served over
//! the confined `mural-wp://` scheme fails with NotSupportedError. Small files
//! can be played as blobs, but a scene's video texture can be hundreds of MB
//! (3650942631: 450 + 210 MB). This server lets WebKit stream them natively.
//!
//! Its surface is kept to what that needs:
//! - bound to 127.0.0.1 on an ephemeral port, `Host` must match (rebinding);
//! - every path starts with a random per-process token the page alone knows;
//! - `GET`/`HEAD` of media extensions only, resolved through the same
//!   confinement as the scheme (no traversal, no symlinks out of the wallpaper);
//! - byte ranges, streamed from disk; CORS for the `mural-wp://wallpaper`
//!   origin only, which WebGL needs to upload video frames untainted.

use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

const ORIGIN: &str = "mural-wp://wallpaper";
const MEDIA_EXTS: &[&str] = &["mp4", "m4v", "webm", "mov", "mkv", "mp3", "ogg", "oga", "opus", "wav", "flac", "m4a"];

static BASE: OnceLock<String> = OnceLock::new();

/// Start the server for `root` (already canonical). Returns the base URL,
/// `http://127.0.0.1:<port>/<token>/`, or None if it could not start.
pub fn start(root: &Path) -> Option<&'static str> {
    if let Some(b) = BASE.get() {
        return Some(b.as_str());
    }
    let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|e| log::warn!("[media-http] bind: {e}")).ok()?;
    let port = listener.local_addr().ok()?.port();
    let token = random_token()?;
    let root = root.to_path_buf();
    let host = format!("127.0.0.1:{port}");
    let prefix = format!("/{token}/");
    std::thread::Builder::new()
        .name("media-http".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                let (root, host, prefix) = (root.clone(), host.clone(), prefix.clone());
                let _ = std::thread::Builder::new()
                    .name("media-http-conn".into())
                    .spawn(move || serve(stream, &root, &host, &prefix));
            }
        })
        .ok()?;
    let _ = BASE.set(format!("http://127.0.0.1:{port}/{token}/"));
    log::info!("[media-http] serving wallpaper media on 127.0.0.1:{port}");
    BASE.get().map(String::as_str)
}

/// Script that tells the page where media is served, if the server runs.
pub fn bootstrap_js() -> String {
    match BASE.get() {
        Some(b) => format!("window.__muralMediaBase = {};\n", serde_json::json!(b)),
        None => String::new(),
    }
}

/// For web wallpapers: point same-origin `<video>`/`<audio>`/`<source>` media at
/// the loopback server, since WebKit refuses to play them over `mural-wp://`
/// (821121123's `<video autoplay src="scene.webm">` stayed black). Scene
/// harnesses rewrite their own video layers.
pub const WEB_MEDIA_REWRITE_JS: &str = r#"(function () {
  var B = window.__muralMediaBase;
  if (!B || /^(https?|file|blob|data):$/.test(location.protocol)) return;
  var EXT = /\.(mp4|m4v|webm|mov|mkv|mp3|ogg|oga|opus|wav|flac|m4a)$/i;
  function fix(el) {
    var a = el.getAttribute && el.getAttribute("src");
    if (!a) return;
    var u;
    try { u = new URL(a, document.baseURI); } catch (e) { return; }
    if (u.protocol !== location.protocol || !EXT.test(u.pathname)) return;
    el.setAttribute("src", B + u.pathname.replace(/^\//, ""));
    var media = el.tagName === "SOURCE" ? el.parentNode : null;
    if (media && media.load) media.load();
  }
  function scan(n) {
    if (n.matches && n.matches("video,audio,source")) fix(n);
    if (n.querySelectorAll) n.querySelectorAll("video[src],audio[src],source[src]").forEach(fix);
  }
  new MutationObserver(function (ms) {
    ms.forEach(function (m) {
      if (m.type === "attributes") fix(m.target); else m.addedNodes.forEach(scan);
    });
  }).observe(document, { childList: true, subtree: true, attributes: true, attributeFilter: ["src"] });
  var d = Object.getOwnPropertyDescriptor(HTMLMediaElement.prototype, "src");
  if (d && d.set) Object.defineProperty(HTMLMediaElement.prototype, "src", {
    get: d.get, configurable: true,
    set: function (v) { d.set.call(this, v); fix(this); }
  });
})();
"#;

fn random_token() -> Option<String> {
    let mut b = [0u8; 16];
    std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b)).ok()?;
    Some(b.iter().map(|x| format!("{x:02x}")).collect())
}

struct Request {
    method: String,
    path: String,
    host: Option<String>,
    range: Option<String>,
}

fn read_request(stream: &TcpStream) -> Option<Request> {
    let mut reader = BufReader::new(stream.try_clone().ok()?.take(16 * 1024));
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    let mut parts = line.split_whitespace();
    let (method, path) = (parts.next()?.to_string(), parts.next()?.to_string());
    let (mut host, mut range) = (None, None);
    loop {
        let mut h = String::new();
        if reader.read_line(&mut h).ok()? == 0 || h.trim().is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            match k.trim().to_ascii_lowercase().as_str() {
                "host" => host = Some(v.trim().to_string()),
                "range" => range = Some(v.trim().to_string()),
                _ => {}
            }
        }
    }
    Some(Request { method, path, host, range })
}

fn serve(mut stream: TcpStream, root: &Path, host: &str, prefix: &str) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let Some(req) = read_request(&stream) else { return };
    let respond = |s: &mut TcpStream, status: &str| {
        let _ = write!(s, "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    };
    if req.host.as_deref() != Some(host) {
        return respond(&mut stream, "421 Misdirected Request");
    }
    if req.method != "GET" && req.method != "HEAD" {
        return respond(&mut stream, "405 Method Not Allowed");
    }
    let Some(file) = resolve(root, prefix, &req.path) else {
        return respond(&mut stream, "404 Not Found");
    };
    let Ok(mut f) = std::fs::File::open(&file) else { return respond(&mut stream, "404 Not Found") };
    let Ok(len) = f.metadata().map(|m| m.len()) else { return respond(&mut stream, "404 Not Found") };
    let (status, start, end) = match req.range.as_deref().map(|r| parse_range(r, len)) {
        None => ("200 OK", 0, len.saturating_sub(1)),
        Some(Some((a, b))) => ("206 Partial Content", a, b),
        Some(None) => {
            let _ = write!(stream, "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{len}\r\n\
                Content-Length: 0\r\nConnection: close\r\n\r\n");
            return;
        }
    };
    let count = if len == 0 { 0 } else { end - start + 1 };
    let mut head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {}\r\nContent-Length: {count}\r\nAccept-Ranges: bytes\r\n\
         Access-Control-Allow-Origin: {ORIGIN}\r\nCache-Control: no-store\r\nConnection: close\r\n",
        mime(&file)
    );
    if status.starts_with("206") {
        head.push_str(&format!("Content-Range: bytes {start}-{end}/{len}\r\n"));
    }
    head.push_str("\r\n");
    if stream.write_all(head.as_bytes()).is_err() || req.method == "HEAD" || count == 0 {
        return;
    }
    if f.seek(SeekFrom::Start(start)).is_ok() {
        let _ = std::io::copy(&mut f.take(count), &mut stream);
    }
}

/// `/<token>/<relative path>` → a media file inside `root`, or None.
fn resolve(root: &Path, prefix: &str, path: &str) -> Option<PathBuf> {
    let rel = path.split('?').next()?.strip_prefix(prefix)?;
    let file = crate::runtime::confined_wallpaper_path(root, &format!("/{rel}"))?;
    let ext = file.extension()?.to_str()?.to_ascii_lowercase();
    (file.is_file() && MEDIA_EXTS.contains(&ext.as_str())).then_some(file)
}

/// One `bytes=a-b`, `bytes=a-` or `bytes=-n` range, clamped to the file.
fn parse_range(v: &str, len: u64) -> Option<(u64, u64)> {
    let spec = v.strip_prefix("bytes=")?;
    if spec.contains(',') || len == 0 {
        return None;
    }
    let (a, b) = spec.split_once('-')?;
    let (start, end) = match (a.trim(), b.trim()) {
        ("", n) => {
            let n: u64 = n.parse().ok()?;
            (len.saturating_sub(n), len - 1)
        }
        (a, "") => (a.parse().ok()?, len - 1),
        (a, b) => (a.parse().ok()?, b.parse::<u64>().ok()?.min(len - 1)),
    };
    (start <= end && start < len).then_some((start, end))
}

fn mime(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase().as_str() {
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "mkv" => "video/x-matroska",
        "mp3" => "audio/mpeg",
        "ogg" | "oga" | "opus" => "audio/ogg",
        "wav" => "audio/wav",
        "flac" => "audio/flac",
        "m4a" => "audio/mp4",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges() {
        assert_eq!(parse_range("bytes=0-", 10), Some((0, 9)));
        assert_eq!(parse_range("bytes=2-4", 10), Some((2, 4)));
        assert_eq!(parse_range("bytes=8-99", 10), Some((8, 9)));
        assert_eq!(parse_range("bytes=-3", 10), Some((7, 9)));
        assert_eq!(parse_range("bytes=10-", 10), None);
        assert_eq!(parse_range("bytes=0-1,4-5", 10), None);
        assert_eq!(parse_range("items=0-1", 10), None);
    }

    fn get(port: u16, host: &str, path: &str, range: Option<&str>) -> String {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let r = range.map(|r| format!("Range: {r}\r\n")).unwrap_or_default();
        write!(s, "GET {path} HTTP/1.1\r\nHost: {host}\r\n{r}\r\n").unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        out
    }

    #[test]
    fn serves_only_confined_media_with_the_token() {
        let dir = std::env::temp_dir().join(format!("mural-media-http-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("sub/clip one.mp4"), b"0123456789").unwrap();
        std::fs::write(dir.join("index.html"), b"<html>").unwrap();
        let root = dir.canonicalize().unwrap();
        let base = start(&root).unwrap();
        let url = base.strip_prefix("http://").unwrap();
        let (host, rest) = url.split_once('/').unwrap();
        let port: u16 = host.rsplit(':').next().unwrap().parse().unwrap();
        let prefix = format!("/{rest}");

        let ok = get(port, host, &format!("{prefix}sub/clip%20one.mp4"), Some("bytes=2-4"));
        assert!(ok.starts_with("HTTP/1.1 206"), "{ok}");
        assert!(ok.contains("Content-Range: bytes 2-4/10") && ok.ends_with("234"), "{ok}");
        assert!(ok.contains("Access-Control-Allow-Origin: mural-wp://wallpaper"));
        let full = get(port, host, &format!("{prefix}sub/clip%20one.mp4"), None);
        assert!(full.starts_with("HTTP/1.1 200") && full.ends_with("0123456789"), "{full}");

        // Not media, wrong token, traversal, wrong Host.
        assert!(get(port, host, &format!("{prefix}index.html"), None).starts_with("HTTP/1.1 404"));
        assert!(get(port, host, "/0000/sub/clip%20one.mp4", None).starts_with("HTTP/1.1 404"));
        assert!(get(port, host, &format!("{prefix}../../etc/passwd"), None).starts_with("HTTP/1.1 404"));
        assert!(get(port, "evil.example", &format!("{prefix}sub/clip%20one.mp4"), None).starts_with("HTTP/1.1 421"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
