//! Now-playing media for wallpapers: MPRIS metadata + album art + synced lyrics.
//!
//! A background thread polls the active MPRIS player (via `playerctld`, the
//! standard aggregator) over D-Bus once per second for playback status,
//! metadata, album-art URL and position. On track change it fetches synced
//! lyrics from LRCLIB and parses the `[mm:ss.xx]` LRC timestamps into timed
//! lines. Results are published to a shared `MediaSnapshot`, mirroring the
//! `audio` module. `runtime.rs` reads the snapshot and injects it into the
//! WebView as `window.MuralMedia`.
//!
//! Position is sampled only once per poll; `current_position()` extrapolates
//! using wall-clock time so lyric-line sync stays smooth between polls.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::OwnedValue;

const MPRIS_DEST: &str = "org.mpris.MediaPlayer2.playerctld";
const MPRIS_PATH: &str = "/org/mpris/MediaPlayer2";
const PROPS_IFACE: &str = "org.freedesktop.DBus.Properties";
const PLAYER_IFACE: &str = "org.mpris.MediaPlayer2.Player";
const POLL: Duration = Duration::from_millis(1000);
const UA: &str = "Mural/0.1 (https://github.com/peterwinkler/mural)";

/// One timed lyric line (seconds, text).
#[derive(Clone, Debug)]
pub struct LyricLine {
    pub time: f64,
    pub text: String,
}

/// Snapshot of the currently-playing track. Cloned cheaply for injection.
#[derive(Clone)]
pub struct MediaSnapshot {
    pub playing: bool,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub art_url: String,
    pub track_id: String,
    pub duration: f64,
    /// Position sampled at `polled_at`; use `current_position()` for "now".
    position: f64,
    polled_at: Option<Instant>,
    pub lyrics: Vec<LyricLine>,
}

impl Default for MediaSnapshot {
    fn default() -> Self {
        Self {
            playing: false,
            title: String::new(),
            artist: String::new(),
            album: String::new(),
            art_url: String::new(),
            track_id: String::new(),
            duration: 0.0,
            position: 0.0,
            polled_at: None,
            lyrics: Vec::new(),
        }
    }
}

impl MediaSnapshot {
    /// Playback position "now", extrapolated from the last poll while playing.
    pub fn current_position(&self) -> f64 {
        let base = self.position;
        if self.playing {
            if let Some(t) = self.polled_at {
                let p = base + t.elapsed().as_secs_f64();
                return if self.duration > 0.0 { p.min(self.duration) } else { p };
            }
        }
        base
    }

    /// Index of the current lyric line for `pos` (last line with time <= pos),
    /// or None before the first line / when there are no lyrics.
    pub fn current_lyric_index(&self, pos: f64) -> Option<usize> {
        if self.lyrics.is_empty() {
            return None;
        }
        let mut idx = None;
        for (i, l) in self.lyrics.iter().enumerate() {
            if l.time <= pos + 0.001 {
                idx = Some(i);
            } else {
                break;
            }
        }
        idx
    }
}

/// Start the MPRIS poll thread. Returns the shared snapshot. The thread runs
/// for the process lifetime (the runtime is one-shot per wallpaper).
pub fn start() -> Arc<Mutex<MediaSnapshot>> {
    let snap = Arc::new(Mutex::new(MediaSnapshot::default()));
    let out = snap.clone();
    std::thread::Builder::new()
        .name("mural-media".into())
        .spawn(move || poll_loop(snap))
        .ok();
    out
}

fn poll_loop(snap: Arc<Mutex<MediaSnapshot>>) {
    // Reconnect on failure (player not up yet, D-Bus hiccup).
    loop {
        match Connection::session().and_then(|c| {
            Proxy::new(&c, MPRIS_DEST, MPRIS_PATH, PROPS_IFACE)
        }) {
            Ok(proxy) => run_with_proxy(&proxy, &snap),
            Err(e) => log::warn!("[media] D-Bus connect failed: {e}"),
        }
        std::thread::sleep(Duration::from_secs(3));
    }
}

fn run_with_proxy(proxy: &Proxy, snap: &Arc<Mutex<MediaSnapshot>>) {
    let mut last_track = String::new();
    let mut lyrics: Vec<LyricLine> = Vec::new();
    loop {
        let status = get_prop(proxy, "PlaybackStatus")
            .and_then(|v| String::try_from(v).ok())
            .unwrap_or_default();
        if status.is_empty() {
            // playerctld present but no player — clear and keep polling.
            *snap.lock().unwrap() = MediaSnapshot::default();
            std::thread::sleep(POLL);
            continue;
        }
        let playing = status == "Playing";
        let position = get_prop(proxy, "Position")
            .and_then(|v| i64::try_from(v).ok())
            .map(|us| us as f64 / 1_000_000.0)
            .unwrap_or(0.0);

        let meta = get_prop(proxy, "Metadata")
            .and_then(|v| <std::collections::HashMap<String, OwnedValue>>::try_from(v).ok())
            .unwrap_or_default();
        let title = meta_str(&meta, "xesam:title");
        let artist = meta_str_arr(&meta, "xesam:artist");
        let album = meta_str(&meta, "xesam:album");
        let art_url = meta_str(&meta, "mpris:artUrl");
        let track_id = meta_str(&meta, "mpris:trackid");
        let duration = meta
            .get("mpris:length")
            .and_then(|v| i64::try_from(v.try_clone().ok()?).ok())
            .map(|us| us as f64 / 1_000_000.0)
            .unwrap_or(0.0);

        // Track change → refetch lyrics (use trackid, else title+artist as key).
        let key = if track_id.is_empty() {
            format!("{title}\u{1}{artist}")
        } else {
            track_id.clone()
        };
        if key != last_track {
            last_track = key;
            lyrics = if title.is_empty() {
                Vec::new()
            } else {
                fetch_lyrics(&artist, &title, &album, duration).unwrap_or_default()
            };
            log::info!(
                "[media] now playing: {} — {} ({} lyric lines)",
                artist, title, lyrics.len()
            );
        }

        {
            let mut s = snap.lock().unwrap();
            s.playing = playing;
            s.title = title;
            s.artist = artist;
            s.album = album;
            s.art_url = art_url;
            s.track_id = track_id;
            s.duration = duration;
            s.position = position;
            s.polled_at = Some(Instant::now());
            s.lyrics = lyrics.clone();
        }
        std::thread::sleep(POLL);
    }
}

fn get_prop(proxy: &Proxy, name: &str) -> Option<OwnedValue> {
    proxy.call("Get", &(PLAYER_IFACE, name)).ok()
}

fn meta_str(meta: &std::collections::HashMap<String, OwnedValue>, key: &str) -> String {
    meta.get(key)
        .and_then(|v| v.try_clone().ok())
        .and_then(|v| String::try_from(v).ok())
        .unwrap_or_default()
}

fn meta_str_arr(meta: &std::collections::HashMap<String, OwnedValue>, key: &str) -> String {
    // xesam:artist is an array of strings; join, or fall back to a plain string.
    if let Some(v) = meta.get(key).and_then(|v| v.try_clone().ok()) {
        if let Ok(arr) = Vec::<String>::try_from(v.try_clone().unwrap_or_else(|_| v.try_clone().unwrap())) {
            return arr.join(", ");
        }
        if let Ok(s) = String::try_from(v) {
            return s;
        }
    }
    String::new()
}

// ── LRCLIB ──────────────────────────────────────────────────────────────────

fn fetch_lyrics(artist: &str, title: &str, album: &str, duration: f64) -> Option<Vec<LyricLine>> {
    let dur = duration.round() as i64;
    let resp = ureq::get("https://lrclib.net/api/get")
        .set("User-Agent", UA)
        .timeout(Duration::from_secs(10))
        .query("artist_name", artist)
        .query("track_name", title)
        .query("album_name", album)
        .query("duration", &dur.to_string())
        .call();
    let body = match resp {
        Ok(r) => r.into_string().ok()?,
        Err(ureq::Error::Status(404, _)) => return Some(Vec::new()), // no match
        Err(e) => {
            log::warn!("[media] LRCLIB error: {e}");
            return None;
        }
    };
    let json: serde_json::Value = serde_json::from_str(&body).ok()?;
    let synced = json.get("syncedLyrics").and_then(|v| v.as_str()).unwrap_or("");
    if synced.is_empty() {
        return Some(Vec::new());
    }
    Some(parse_lrc(synced))
}

/// Parse LRC text into timed lines, sorted by time. Handles multiple
/// `[mm:ss.xx]` timestamps per line and `[mm:ss]` (no centiseconds).
fn parse_lrc(lrc: &str) -> Vec<LyricLine> {
    let mut out = Vec::new();
    for raw in lrc.lines() {
        // Collect leading timestamps, then the remaining text.
        let mut rest = raw;
        let mut times = Vec::new();
        while rest.starts_with('[') {
            let Some(close) = rest.find(']') else { break };
            let tag = &rest[1..close];
            if let Some(t) = parse_timestamp(tag) {
                times.push(t);
                rest = &rest[close + 1..];
            } else {
                break; // non-time tag like [ar:...]; stop
            }
        }
        let text = rest.trim().to_string();
        for t in times {
            out.push(LyricLine { time: t, text: text.clone() });
        }
    }
    out.sort_by(|a, b| a.time.partial_cmp(&b.time).unwrap_or(std::cmp::Ordering::Equal));
    out
}

fn parse_timestamp(tag: &str) -> Option<f64> {
    // mm:ss or mm:ss.xx (xx = centiseconds or milliseconds)
    let (mm, rest) = tag.split_once(':')?;
    let minutes: f64 = mm.trim().parse().ok()?;
    let seconds: f64 = rest.trim().parse().ok()?;
    if !(0.0..60.0).contains(&seconds) && rest.contains('.') {
        // Guard against malformed; still allow ss>=60 rare cases via plain parse.
    }
    Some(minutes * 60.0 + seconds)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_lrc_basic() {
        let lrc = "[ar:Artist]\n[00:14.20] line one\n[00:18.36] line two\n";
        let lines = parse_lrc(lrc);
        assert_eq!(lines.len(), 2);
        assert!((lines[0].time - 14.20).abs() < 0.001);
        assert_eq!(lines[0].text, "line one");
        assert!((lines[1].time - 18.36).abs() < 0.001);
    }

    #[test]
    fn test_parse_lrc_multi_timestamp() {
        let lines = parse_lrc("[00:10.00][01:10.00] repeated\n");
        assert_eq!(lines.len(), 2);
        assert!((lines[0].time - 10.0).abs() < 0.001);
        assert!((lines[1].time - 70.0).abs() < 0.001);
    }

    /// Live check against the running MPRIS player. Non-graphical.
    /// Run with: cargo test --bin mural-runtime media_live -- --ignored --nocapture
    #[test]
    #[ignore]
    fn media_live() {
        let snap = start();
        std::thread::sleep(Duration::from_secs(6));
        let s = snap.lock().unwrap().clone();
        println!("playing={} | {} — {}", s.playing, s.artist, s.title);
        println!("album={} dur={:.0}s pos={:.1}s", s.album, s.duration, s.current_position());
        println!("artUrl={}", s.art_url);
        println!("lyrics: {} lines", s.lyrics.len());
        let pos = s.current_position();
        if let Some(i) = s.current_lyric_index(pos) {
            println!("current line [{:.1}s]: {}", s.lyrics[i].time, s.lyrics[i].text);
            for l in s.lyrics.iter().skip(i.saturating_sub(0)).take(3) {
                println!("   [{:.1}] {}", l.time, l.text);
            }
        }
    }

    #[test]
    fn test_current_lyric_index() {
        let mut s = MediaSnapshot::default();
        s.lyrics = vec![
            LyricLine { time: 0.0, text: "a".into() },
            LyricLine { time: 10.0, text: "b".into() },
            LyricLine { time: 20.0, text: "c".into() },
        ];
        assert_eq!(s.current_lyric_index(5.0), Some(0));
        assert_eq!(s.current_lyric_index(15.0), Some(1));
        assert_eq!(s.current_lyric_index(25.0), Some(2));
    }
}
