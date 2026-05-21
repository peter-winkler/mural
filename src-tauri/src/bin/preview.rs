//! mural-preview — quick iteration tool for scene wallpaper debugging.
//!
//! Usage: cargo run --bin preview -- <wallpaper_dir>
//!
//! 1. Reads mural.json from the wallpaper directory.
//! 2. Regenerates __scene_harness.html.
//! 3. Starts an HTTP server on a random port that:
//!    - Serves any file under the wallpaper dir (GET /file/<relpath>)
//!    - Injects console-forwarding JS into HTML responses
//!    - Accepts POST /__log from the injected JS and prints to stdout
//! 4. Opens the browser at the harness URL.
//!    (Press F12 for full devtools; shader compile errors also stream here.)

use anyhow::{Context, Result};
use mural_lib::wallpaper::{manifest::MuralManifest, scene_harness::generate_scene_harness};
use std::{
    net::TcpListener,
    path::{Path, PathBuf},
};

fn main() -> Result<()> {
    let dir = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .context("Usage: mural-preview <wallpaper_dir>")?;
    let dir = dir.canonicalize().with_context(|| format!("Not found: {}", dir.display()))?;

    // 1. Load manifest and regenerate harness
    let manifest = MuralManifest::load(&dir).context("Failed to read mural.json")?;
    let harness = generate_scene_harness(&manifest, &dir).context("Failed to generate harness")?;
    let harness_path = dir.join("__scene_harness.html");
    std::fs::write(&harness_path, &harness).context("Failed to write __scene_harness.html")?;
    eprintln!("[preview] Harness written to {}", harness_path.display());

    // 2. Bind HTTP server on a random port
    let listener = TcpListener::bind("127.0.0.1:0").context("Failed to bind")?;
    let port = listener.local_addr()?.port();
    let url = format!("http://127.0.0.1:{port}/__scene_harness.html");
    eprintln!("[preview] Serving on {url}");
    eprintln!("[preview] Logs will stream below. Press Ctrl+C to quit.\n");

    // 3. Open browser
    let _ = std::process::Command::new("xdg-open").arg(&url).spawn();

    // 4. Serve requests
    for stream in listener.incoming() {
        match stream {
            Ok(s) => {
                let dir2 = dir.clone();
                std::thread::spawn(move || {
                    if let Err(e) = handle(s, &dir2) {
                        eprintln!("[preview] handler error: {e}");
                    }
                });
            }
            Err(e) => eprintln!("[preview] accept error: {e}"),
        }
    }
    Ok(())
}

fn handle(mut stream: std::net::TcpStream, wallpaper_dir: &Path) -> Result<()> {
    use std::io::{Read, Write};

    let mut buf = vec![0u8; 16384];
    let n = stream.read(&mut buf)?;
    let request = std::str::from_utf8(&buf[..n]).unwrap_or("");
    let first_line = request.lines().next().unwrap_or("");
    let mut parts = first_line.splitn(3, ' ');
    let method = parts.next().unwrap_or("GET");
    let url    = parts.next().unwrap_or("/");

    // POST /__log — forwarded console message from browser JS
    if method == "POST" && url.starts_with("/__log") {
        // Body follows the blank line
        let body_start = request.find("\r\n\r\n").map(|i| i + 4).unwrap_or(request.len());
        let body = &request[body_start..];
        print_log(body);
        let response = "HTTP/1.1 204 No Content\r\nAccess-Control-Allow-Origin: *\r\n\r\n";
        stream.write_all(response.as_bytes())?;
        return Ok(());
    }

    // OPTIONS preflight (CORS)
    if method == "OPTIONS" {
        let response = "HTTP/1.1 204 No Content\r\n\
            Access-Control-Allow-Origin: *\r\n\
            Access-Control-Allow-Methods: POST, GET\r\n\
            Access-Control-Allow-Headers: Content-Type\r\n\r\n";
        stream.write_all(response.as_bytes())?;
        return Ok(());
    }

    // GET — strip leading slash and query string, then URL-decode.
    let rel = url.trim_start_matches('/');
    let rel = rel.splitn(2, '?').next().unwrap_or(rel);
    let rel = urlencoding::decode(rel).unwrap_or_else(|_| std::borrow::Cow::Borrowed(rel));
    let rel: &str = &rel;
    // When the harness is served from this HTTP server (not from Tauri's asset://
    // or file://), <img src> tags contain absolute filesystem paths.  The browser
    // requests them as /home/peter/... — reconstruct the absolute path and serve
    // directly if it falls inside the wallpaper directory.
    let abs_attempt = PathBuf::from(format!("/{rel}"));
    let file_path = if abs_attempt.starts_with(wallpaper_dir) {
        abs_attempt
    } else {
        wallpaper_dir.join(rel)
    };

    // Security: must stay inside the wallpaper dir
    let canonical = file_path.canonicalize().unwrap_or_default();
    if !canonical.starts_with(wallpaper_dir) {
        stream.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n")?;
        return Ok(());
    }

    if !file_path.exists() {
        stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n")?;
        return Ok(());
    }

    let mime = mime_type(&file_path);
    let is_html = mime.starts_with("text/html");

    if is_html {
        let html = std::fs::read_to_string(&file_path)?;
        let injected = inject_log_bridge(&html);
        let header = format!(
            "HTTP/1.1 200 OK\r\n\
             Content-Type: {mime}\r\n\
             Content-Length: {}\r\n\
             Access-Control-Allow-Origin: *\r\n\
             Connection: close\r\n\r\n",
            injected.len()
        );
        stream.write_all(header.as_bytes())?;
        stream.write_all(injected.as_bytes())?;
    } else {
        let bytes = std::fs::read(&file_path)?;
        let header = format!(
            "HTTP/1.1 200 OK\r\n\
             Content-Type: {mime}\r\n\
             Content-Length: {}\r\n\
             Access-Control-Allow-Origin: *\r\n\
             Connection: close\r\n\r\n",
            bytes.len()
        );
        stream.write_all(header.as_bytes())?;
        stream.write_all(&bytes)?;
    }
    Ok(())
}

/// Parse a JSON log entry from the injected bridge and pretty-print it.
fn print_log(body: &str) {
    // Expected: {"level":"error","msg":"..."}
    let level = extract_json_str(body, "level").unwrap_or("log");
    let msg   = extract_json_str(body, "msg").unwrap_or(body);
    let prefix = match level {
        "error" => "\x1b[31m[ERROR]\x1b[0m",
        "warn"  => "\x1b[33m[WARN ]\x1b[0m",
        _       => "\x1b[90m[log  ]\x1b[0m",
    };
    println!("{prefix} {msg}");
}

fn extract_json_str<'a>(json: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("\"{key}\":\"");
    let start  = json.find(&needle)? + needle.len();
    let rest   = &json[start..];
    let end    = rest.find('"')?;
    Some(&rest[..end])
}

/// Inject console-forwarding bridge just before </head>.
fn inject_log_bridge(html: &str) -> String {
    let bridge = r#"<script>
(function(){
  var _orig={log:console.log,warn:console.warn,error:console.error};
  function _fwd(level,args){
    var msg=Array.from(args).map(function(a){
      try{return typeof a==='object'?JSON.stringify(a):String(a);}catch(e){return String(a);}
    }).join(' ');
    fetch('/__log',{method:'POST',headers:{'Content-Type':'application/json'},
      body:JSON.stringify({level:level,msg:msg})}).catch(function(){});
  }
  console.log=function(){_orig.log.apply(console,arguments);_fwd('log',arguments);};
  console.warn=function(){_orig.warn.apply(console,arguments);_fwd('warn',arguments);};
  console.error=function(){_orig.error.apply(console,arguments);_fwd('error',arguments);};
})();
</script>"#;

    let lower = html.to_lowercase();
    if let Some(pos) = lower.find("</head>") {
        let mut s = html.to_string();
        s.insert_str(pos, bridge);
        s
    } else {
        format!("{bridge}{html}")
    }
}

fn mime_type(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref() {
        Some("html") | Some("htm") => "text/html; charset=utf-8",
        Some("js")                 => "text/javascript",
        Some("css")                => "text/css",
        Some("json")               => "application/json",
        Some("png")                => "image/png",
        Some("jpg") | Some("jpeg")=> "image/jpeg",
        Some("gif")                => "image/gif",
        Some("webp")               => "image/webp",
        Some("glsl")               => "text/plain",
        _                          => "application/octet-stream",
    }
}
