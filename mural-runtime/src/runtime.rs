//! GTK3 application setup, WebView lifecycle, and IPC ↔ WebView bridge.

#![allow(deprecated)] // glib::MainContext::channel is deprecated but still functional

use anyhow::{bail, Context, Result};
use glib::Priority;
use gtk::prelude::*;
use std::path::{Path, PathBuf};
use webkit2gtk::WebView;
use webkit2gtk::WebViewExt;

use crate::audio::AudioSnapshot;
use crate::media::MediaSnapshot;
use crate::desktop;
use crate::ipc::{self, IpcRequest};
use crate::settings::Settings;

// Linux signal numbers used to drive pause/resume from a shell watcher
// (`kill -USR1 $(cat <socket>.pid)` to pause, `-USR2` to resume).
const SIGUSR1: i32 = 10;
const SIGUSR2: i32 = 12;

/// JavaScript installed into every loaded page that lets the runtime stop the
/// `requestAnimationFrame` render loop while paused (so WebGL drawing — and
/// GPU/CPU cost — drops to ~0 behind a fullscreen window).
///
/// Crucially it leaves `requestAnimationFrame` *completely untouched* during
/// normal operation — the override only exists while paused, and the original
/// function is restored on resume. So when running, rendering is byte-for-byte
/// the native behaviour (an always-on wrapper measurably disturbed WebKit's
/// continuous rAF clock). While paused, callbacks are stashed instead of
/// scheduled, halting the harness's `frame(){ ...; raf(frame); }` loop; on
/// resume the original rAF is restored and the stashed callbacks re-queued —
/// they fire as soon as the compositor reveals the surface. Harness-agnostic.
const PAUSE_SHIM_JS: &str = r#"(function(){
  if (window.__muralCtl) return;
  var origRAF = window.requestAnimationFrame;
  var pending = [];
  window.__muralCtl = {
    setPaused: function(p){
      if (p) {
        if (window.requestAnimationFrame !== origRAF) return; // already paused
        window.requestAnimationFrame = function(cb){ pending.push(cb); return 0; };
      } else {
        if (window.requestAnimationFrame === origRAF) return; // already running
        window.requestAnimationFrame = origRAF;
        if (pending.length) { var cbs = pending; pending = []; for (var i=0;i<cbs.length;i++) origRAF.call(window, cbs[i]); }
      }
    }
  };
})();"#;

/// Why rendering is currently paused. Rendering runs only when no reason holds.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum PauseReason {
    /// Manual override via IPC `set_paused` or SIGUSR1/SIGUSR2.
    Manual,
    /// A fullscreen window occludes the wallpaper's output.
    Fullscreen,
    /// Running on battery below the configured threshold.
    Battery,
}

/// Arbitrates pause requests from several sources (fullscreen watcher, battery
/// poll, manual control) and applies the effective state to the WebView. Lives
/// on the GTK main thread; cheap to clone (shares one `Rc`).
#[derive(Clone)]
struct PauseController {
    webview: WebView,
    inner: std::rc::Rc<std::cell::RefCell<PauseInner>>,
}

struct PauseInner {
    reasons: std::collections::HashSet<PauseReason>,
    applied: bool,
    loaded: bool,
}

impl PauseController {
    fn new(webview: WebView) -> Self {
        Self {
            webview,
            inner: std::rc::Rc::new(std::cell::RefCell::new(PauseInner {
                reasons: std::collections::HashSet::new(),
                applied: false,
                loaded: false,
            })),
        }
    }

    /// Add or remove a pause reason, then reconcile the WebView.
    fn set_reason(&self, reason: PauseReason, active: bool) {
        {
            let mut inner = self.inner.borrow_mut();
            let changed = if active {
                inner.reasons.insert(reason)
            } else {
                inner.reasons.remove(&reason)
            };
            if !changed {
                return;
            }
        }
        self.apply();
    }

    /// Push the effective paused state (any reason active) to the page.
    fn apply(&self) {
        let want = {
            let inner = self.inner.borrow();
            if !inner.loaded {
                return; // shim not installed yet; on_loaded() will reconcile.
            }
            !inner.reasons.is_empty()
        };
        {
            let mut inner = self.inner.borrow_mut();
            if want == inner.applied {
                return;
            }
            inner.applied = want;
        }
        run_js(
            &self.webview,
            &format!("if(window.__muralCtl)window.__muralCtl.setPaused({want});"),
        );
        if !want {
            // Pausing idles WebKit's GdkFrameClock, which also drives committing
            // rendered frames to the Wayland surface. The page's rAF loop resumes
            // on its own, but without a frame-clock tick WebKit keeps drawing
            // without presenting — the screen stays frozen on the last frame.
            // queue_draw forces the clock to tick. We kick a few times over the
            // next second because at resume the occluding window may still be
            // closing/revealing, and a single early kick fires before the surface
            // is visible again.
            self.webview.queue_draw();
            let wv = self.webview.clone();
            let kicks = std::rc::Rc::new(std::cell::Cell::new(0u8));
            glib::timeout_add_local(std::time::Duration::from_millis(200), move || {
                wv.queue_draw();
                let n = kicks.get() + 1;
                kicks.set(n);
                if n < 5 { glib::ControlFlow::Continue } else { glib::ControlFlow::Break }
            });
        }
        log::info!("[pause] render {}", if want { "paused" } else { "resumed" });
    }

    /// Called when a page finishes loading: (re)install the shim, apply fps, and
    /// reconcile the pause state onto the fresh page.
    fn on_loaded(&self) {
        run_js(&self.webview, PAUSE_SHIM_JS);
        {
            let mut inner = self.inner.borrow_mut();
            inner.loaded = true;
            inner.applied = false; // fresh page starts unpaused
        }
        self.apply();
    }
}

// ── Entry point ───────────────────────────────────────────────────────────────

/// Run the mural-runtime GTK3 application (blocking until the wallpaper stops).
///
/// When `preview` is true the window is shown as a normal floating window
/// instead of being positioned as a desktop background.
pub fn run(wallpaper_dir: PathBuf, socket_path: PathBuf, pid_path: PathBuf, monitor_index: u32, preview: bool) -> Result<()> {
    let audio_enabled = read_manifest_audio_flag(&wallpaper_dir);
    let media_enabled = read_manifest_bool_flag(&wallpaper_dir, "media");
    let app_settings = Settings::load();
    let entry_url = resolve_entry_url(&wallpaper_dir)?;

    // Write PID file so the Tauri app can find us for SIGSTOP/SIGCONT.
    let _ = std::fs::write(&pid_path, std::process::id().to_string());
    log::info!("[runtime] PID file: {}", pid_path.display());
    log::info!("[runtime] Loading: {}", entry_url);

    gtk::init().context("Failed to initialize GTK")?;

    // Channel for IPC thread → GTK main thread communication.
    #[allow(deprecated)]
    let (ipc_tx, ipc_rx) = glib::MainContext::channel::<IpcRequest>(Priority::DEFAULT);

    // Channel for runtime → IPC server shutdown.
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
    let stop_tx = std::sync::Mutex::new(Some(stop_tx));

    let socket_path_clone = socket_path.clone();
    let ipc_tx_clone = ipc_tx.clone();

    // Spawn a dedicated OS thread running a tokio runtime for the IPC server.
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("tokio runtime");
        rt.block_on(async move {
            if let Err(e) = ipc::serve(&socket_path_clone, ipc_tx_clone, stop_rx).await {
                log::error!("[ipc] Server error: {}", e);
            }
        });
    });

    // Create the top-level window.
    let window = gtk::Window::new(gtk::WindowType::Toplevel);
    window.set_title("mural-runtime");

    // Position the window — wallpaper mode anchors to screen edges,
    // preview mode just shows a normal resizable floating window.
    if preview {
        window.set_default_size(1280, 720);
        window.set_title("Mural Preview");
    } else {
        desktop::setup_as_wallpaper(&window);
    }

    // Create and configure the WebView.
    let webview = WebView::new();
    setup_webview(&webview, monitor_index);
    webview.load_uri(&entry_url);
    window.add(&webview);

    // Pause arbitration: install the render-control shim once each page finishes
    // loading, then reconcile any pause state that accumulated before load.
    let controller = PauseController::new(webview.clone());
    {
        let ctl = controller.clone();
        webview.connect_load_changed(move |_, event| {
            if event == webkit2gtk::LoadEvent::Finished {
                ctl.on_loaded();
            }
        });
    }

    // Wire IPC messages to WebView JS calls.
    let webview_clone = webview.clone();
    let window_clone = window.clone();
    let ipc_ctl = controller.clone();
    #[allow(deprecated)]
    ipc_rx.attach(None, move |msg| {
        handle_ipc(&webview_clone, &window_clone, &ipc_ctl, msg);
        glib::ControlFlow::Continue
    });

    // Pause/resume from a shell watcher: SIGUSR1 pauses, SIGUSR2 resumes.
    {
        let ctl = controller.clone();
        glib::unix_signal_add_local(SIGUSR1, move || {
            ctl.set_reason(PauseReason::Manual, true);
            glib::ControlFlow::Continue
        });
        let ctl = controller.clone();
        glib::unix_signal_add_local(SIGUSR2, move || {
            ctl.set_reason(PauseReason::Manual, false);
            glib::ControlFlow::Continue
        });
    }

    // Channel for off-main-thread pause sources (fullscreen watcher) to reach
    // the controller on the GTK main thread.
    #[allow(deprecated)]
    let (pause_tx, pause_rx) = glib::MainContext::channel::<(PauseReason, bool)>(Priority::DEFAULT);
    {
        let ctl = controller.clone();
        #[allow(deprecated)]
        pause_rx.attach(None, move |(reason, active)| {
            ctl.set_reason(reason, active);
            glib::ControlFlow::Continue
        });
    }

    // Native fullscreen-occlusion detection (wlr-foreign-toplevel). Started after
    // a short delay so the layer surface is mapped and we can target the monitor
    // it ACTUALLY landed on — the launch `--monitor` index can differ from where
    // the compositor places a background layer (e.g. it lands on the focused
    // output), and occlusion must watch the same output the wallpaper renders on,
    // or a fullscreen window on a different monitor would wrongly pause it.
    let occlusion_slot: std::rc::Rc<std::cell::RefCell<Option<crate::occlusion::OcclusionWatch>>> =
        std::rc::Rc::new(std::cell::RefCell::new(None));
    if app_settings.auto_pause_on_fullscreen {
        let win = window.clone();
        let ptx = pause_tx.clone();
        let slot = occlusion_slot.clone();
        glib::timeout_add_local(std::time::Duration::from_millis(1500), move || {
            let display = gtk::gdk::Display::default();
            let target = win
                .window()
                .and_then(|w| display.as_ref().and_then(|d| d.monitor_at_window(&w)))
                .or_else(|| display.as_ref().and_then(|d| d.monitor(monitor_index as i32)))
                .map(|m| {
                    let g = m.geometry();
                    (g.x(), g.y())
                });
            log::info!("[occlusion] wallpaper surface is on output at xy={target:?}");
            *slot.borrow_mut() = crate::occlusion::start(target, ptx.clone());
            glib::ControlFlow::Break
        });
    }

    // Battery pause: poll AC/charge state and pause below threshold on battery.
    if app_settings.auto_pause_on_battery {
        start_battery_watch(controller.clone(), app_settings.battery_threshold);
    }

    // Start self-contained audio capture if the manifest requests it.
    // Inject audio into the WebView at ~30 Hz. The harness's asymmetric
    // envelope follower (30ms attack / 300ms decay) bridges the gaps smoothly.
    // Using 33ms (not 16ms) halves the run_javascript call rate, preventing
    // the GLib main loop from accumulating a backlog of queued JS callbacks
    // that would cause the smoothed audio values to ratchet upward over time.
    let audio_handle = if audio_enabled {
        let (snapshot, handle) = crate::audio::start(None);
        let webview_audio = webview.clone();
        let js_busy = std::rc::Rc::new(std::cell::Cell::new(false));
        let log_tick = std::rc::Rc::new(std::cell::Cell::new(0u32));
        glib::timeout_add_local(std::time::Duration::from_millis(33), move || {
            if js_busy.get() {
                // Previous run_javascript hasn't completed yet — skip this tick.
                return glib::ControlFlow::Continue;
            }
            let snap = snapshot.lock().unwrap().clone();
            let tick = log_tick.get();
            if tick % 150 == 0 {
                // Log actual audio values every ~5 seconds to diagnose reactivity drift.
                log::info!(
                    "[audio] bass={:.3} mid={:.3} high={:.3} amp={:.3}",
                    snap.bass, snap.mid, snap.high, snap.amplitude
                );
            }
            log_tick.set(tick.wrapping_add(1));
            let js = build_audio_js(&snap);
            js_busy.set(true);
            let busy_clone = js_busy.clone();
            webview_audio.run_javascript(&js, None::<&webkit2gtk::gio::Cancellable>, move |_| {
                busy_clone.set(false);
            });
            glib::ControlFlow::Continue
        });
        Some(handle)
    } else {
        None
    };

    // Start now-playing media polling if the manifest requests it. The MPRIS
    // poll + lyrics fetch run on a background thread; here we inject the full
    // snapshot into `window.MuralMedia` at 4 Hz. The whole object (incl. the
    // lyrics array) is re-sent every tick so the data is correct regardless of
    // when the page finished loading; a `muralmediachange` event fires only when
    // the track actually changes.
    if media_enabled {
        let snapshot = crate::media::start();
        let webview_media = webview.clone();
        let last_track = std::rc::Rc::new(std::cell::RefCell::new(String::new()));
        let mj_busy = std::rc::Rc::new(std::cell::Cell::new(false));
        glib::timeout_add_local(std::time::Duration::from_millis(250), move || {
            if mj_busy.get() {
                return glib::ControlFlow::Continue;
            }
            let snap = snapshot.lock().unwrap().clone();
            let pos = snap.current_position();
            let idx = snap.current_lyric_index(pos);
            let track_changed = *last_track.borrow() != snap.track_id;
            if track_changed {
                *last_track.borrow_mut() = snap.track_id.clone();
            }
            let js = build_media_js(&snap, pos, idx, track_changed);
            mj_busy.set(true);
            let busy = mj_busy.clone();
            webview_media.run_javascript(&js, None::<&webkit2gtk::gio::Cancellable>, move |_| {
                busy.set(false);
            });
            glib::ControlFlow::Continue
        });
    }

    window.connect_delete_event(|_, _| {
        gtk::main_quit();
        glib::Propagation::Proceed
    });

    window.show_all();
    gtk::main();

    // Shut down audio capture.
    if let Some(handle) = audio_handle {
        handle.stop();
    }

    // Send shutdown to IPC server before exit.
    if let Some(tx) = stop_tx.lock().unwrap().take() {
        let _ = tx.send(());
    }
    let _ = std::fs::remove_file(&socket_path);
    let _ = std::fs::remove_file(&pid_path);

    Ok(())
}

// ── WebView setup ─────────────────────────────────────────────────────────────

fn setup_webview(webview: &WebView, _monitor_index: u32) {
    use webkit2gtk::SettingsExt;

    // Allow file:// URLs to access local resources, and enable WebGL.
    let settings = WebViewExt::settings(webview).unwrap_or_else(webkit2gtk::Settings::new);
    settings.set_enable_javascript(true);
    settings.set_enable_webgl(true);
    settings.set_allow_file_access_from_file_urls(true);
    settings.set_allow_universal_access_from_file_urls(true);
    webview.set_settings(&settings);

    // Log load failures.
    webview.connect_load_failed(|_, _, uri, err| {
        log::error!("[webview] Load failed for '{}': {}", uri, err);
        false
    });
}

// ── IPC message dispatch ──────────────────────────────────────────────────────

fn handle_ipc(webview: &WebView, _window: &gtk::Window, controller: &PauseController, msg: IpcRequest) {
    match msg {
        IpcRequest::SetPaused { paused } => {
            controller.set_reason(PauseReason::Manual, paused);
        }

        IpcRequest::SetProperty { name, value } => {
            let js = format!(
                "if (typeof window.__muralSetProperty === 'function') \
                 window.__muralSetProperty({}, {});",
                serde_json::to_string(&name).unwrap(),
                value
            );
            run_js(webview, &js);
        }

        IpcRequest::SetAudio {
            bass,
            mid,
            high,
            amplitude,
            bands,
        } => {
            let bands_js = bands
                .iter()
                .map(|b| b.to_string())
                .collect::<Vec<_>>()
                .join(",");

            let js = format!(
                "if (window.MuralAudio) {{ \
                   window.MuralAudio.enabled = true; \
                   window.MuralAudio.bass = {bass}; \
                   window.MuralAudio.mid = {mid}; \
                   window.MuralAudio.high = {high}; \
                   window.MuralAudio.amplitude = {amplitude}; \
                   var b = [{bands_js}]; \
                   for (var i = 0; i < 32; i++) window.MuralAudio.bands[i] = b[i] || 0; \
                 }}"
            );
            run_js(webview, &js);
        }

        IpcRequest::Reload => {
            webview.reload();
        }

        IpcRequest::Stop => {
            gtk::main_quit();
        }

        IpcRequest::Ping => {
            // No-op — response already sent by ipc::serve.
        }
    }
}

// ── Battery pause ─────────────────────────────────────────────────────────────

/// Poll AC/charge state every 30s and engage [`PauseReason::Battery`] while
/// discharging at or below `threshold` percent.
fn start_battery_watch(controller: PauseController, threshold: u32) {
    let evaluate = move || {
        let (on_battery, capacity) = read_power_state();
        let engage = on_battery && capacity.map_or(false, |c| c <= threshold);
        controller.set_reason(PauseReason::Battery, engage);
    };
    evaluate(); // initial read
    glib::timeout_add_seconds_local(30, move || {
        evaluate();
        glib::ControlFlow::Continue
    });
}

/// Returns `(on_battery, battery_percent)` from `/sys/class/power_supply`.
/// On a desktop with no battery this is `(false, None)`.
fn read_power_state() -> (bool, Option<u32>) {
    let mut ac_online: Option<bool> = None;
    let mut battery_pct: Option<u32> = None;
    if let Ok(entries) = std::fs::read_dir("/sys/class/power_supply") {
        for e in entries.flatten() {
            let p = e.path();
            let ty = std::fs::read_to_string(p.join("type")).unwrap_or_default();
            match ty.trim() {
                "Mains" => {
                    if let Some(o) = std::fs::read_to_string(p.join("online"))
                        .ok()
                        .and_then(|s| s.trim().parse::<u32>().ok())
                    {
                        ac_online = Some(ac_online.unwrap_or(false) || o == 1);
                    }
                }
                "Battery" => {
                    if let Some(c) = std::fs::read_to_string(p.join("capacity"))
                        .ok()
                        .and_then(|s| s.trim().parse::<u32>().ok())
                    {
                        battery_pct = Some(c);
                    }
                }
                _ => {}
            }
        }
    }
    let on_battery = match ac_online {
        Some(online) => !online,
        None => battery_pct.is_some(),
    };
    (on_battery, battery_pct)
}

fn build_audio_js(snap: &AudioSnapshot) -> String {
    let bands_js = snap.bands.iter().map(|b| b.to_string()).collect::<Vec<_>>().join(",");
    format!(
        "if (window.MuralAudio) {{ \
           window.MuralAudio.enabled = true; \
           window.MuralAudio.bass = {bass}; \
           window.MuralAudio.mid = {mid}; \
           window.MuralAudio.high = {high}; \
           window.MuralAudio.amplitude = {amp}; \
           var b = [{bands_js}]; \
           for (var i = 0; i < 32; i++) window.MuralAudio.bands[i] = b[i] || 0; \
         }}",
        bass = snap.bass,
        mid = snap.mid,
        high = snap.high,
        amp = snap.amplitude,
    )
}

/// Build the JS that assigns the full `window.MuralMedia` object (incl. the
/// timed lyrics array). Sent every tick so the metadata is correct no matter
/// when the page loaded. When `track_changed`, also fire a `muralmediachange`
/// event so wallpapers can react to a new song.
fn build_media_js(snap: &MediaSnapshot, pos: f64, idx: Option<usize>, track_changed: bool) -> String {
    use serde_json::json;
    let index = idx.map(|i| i as i64).unwrap_or(-1);
    let current = idx
        .and_then(|i| snap.lyrics.get(i))
        .map(|l| l.text.clone())
        .unwrap_or_default();
    let lines: Vec<serde_json::Value> = snap
        .lyrics
        .iter()
        .map(|l| json!({ "t": l.time, "text": l.text }))
        .collect();
    let obj = json!({
        "playing": snap.playing,
        "title": snap.title,
        "artist": snap.artist,
        "album": snap.album,
        "artUrl": snap.art_url,
        "trackId": snap.track_id,
        "position": pos,
        "duration": snap.duration,
        "hasLyrics": !snap.lyrics.is_empty(),
        "lyrics": { "lines": lines, "index": index, "current": current },
    });
    let event = if track_changed {
        " try { window.dispatchEvent(new CustomEvent('muralmediachange')); } catch(e) {}"
    } else {
        ""
    };
    format!("window.MuralMedia = {obj};{event}")
}

fn read_manifest_audio_flag(wallpaper_dir: &Path) -> bool {
    read_manifest_bool_flag(wallpaper_dir, "audio")
}

fn read_manifest_bool_flag(wallpaper_dir: &Path, key: &str) -> bool {
    let path = wallpaper_dir.join("mural.json");
    let Ok(content) = std::fs::read_to_string(&path) else { return false; };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&content) else { return false; };
    v[key].as_bool().unwrap_or(false)
}

fn run_js(webview: &WebView, script: &str) {
    webview.run_javascript(script, None::<&webkit2gtk::gio::Cancellable>, |result| {
        if let Err(e) = result {
            log::debug!("[webview] JS error: {}", e);
        }
    });
}

// ── Entry URL resolution ──────────────────────────────────────────────────────

/// Determine the file:// URL to load in the WebView from the wallpaper directory.
///
/// - `type: "shader"` → load pre-generated `__mural_harness.html`
/// - `type: "web"`    → load the `entry` field from mural.json
/// - `type: "video"`  → unsupported (rejected)
fn resolve_entry_url(wallpaper_dir: &Path) -> Result<String> {
    let manifest_path = wallpaper_dir.join("mural.json");
    if !manifest_path.exists() {
        bail!("No mural.json found in '{}'", wallpaper_dir.display());
    }

    let content = std::fs::read_to_string(&manifest_path)
        .context("Failed to read mural.json")?;
    let manifest: serde_json::Value =
        serde_json::from_str(&content).context("Failed to parse mural.json")?;

    let wallpaper_type = manifest["type"].as_str().unwrap_or("web");

    let entry_path = match wallpaper_type {
        "shader" => {
            let harness = wallpaper_dir.join("__mural_harness.html");
            if !harness.exists() {
                bail!(
                    "Shader harness not found at '{}'. \
                     Run the wallpaper once through Mural to generate it.",
                    harness.display()
                );
            }
            harness
        }
        "web" => {
            let entry = manifest["entry"]
                .as_str()
                .context("mural.json missing 'entry' field")?;
            let path = wallpaper_dir.join(entry);
            if !path.exists() {
                bail!("Entry file not found: '{}'", path.display());
            }
            path
        }
        "scene" => {
            let harness = wallpaper_dir.join("__scene_harness.html");
            if !harness.exists() {
                bail!(
                    "Scene harness not found at '{}'. \
                     Start or preview the wallpaper through Mural to generate it.",
                    harness.display()
                );
            }
            harness
        }
        "video" => {
            bail!("Video wallpapers must be rendered by the MPV backend, not mural-runtime");
        }
        other => {
            bail!("Unsupported wallpaper type: '{}'", other);
        }
    };

    Ok(format!("file://{}", entry_path.display()))
}
