//! GTK3 application setup, WebView lifecycle, and IPC ↔ WebView bridge.

#![allow(deprecated)] // glib::MainContext::channel is deprecated but still functional

use anyhow::{bail, Context, Result};
use glib::Priority;
use gtk::prelude::*;
use std::path::{Path, PathBuf};

const WEBEXT_LIBRARY: &str = "libmuralwebext.so";

/// Resolve the web-extension directory for both installed and development builds.
/// Installed layouts intentionally take precedence over the build output so a
/// relocated application does not retain a stale absolute `OUT_DIR` path.
pub(crate) fn resolve_webext_dir_for(
    exe: Option<&Path>,
    env_dir: Option<PathBuf>,
    compiled_dir: &Path,
) -> Result<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(dir) = env_dir {
        candidates.push(("MURAL_WEBEXT_DIR", dir));
    }
    if let Some(exe) = exe {
        if let Some(exe_dir) = exe.parent() {
            candidates.push(("installed lib", exe_dir.join("../lib/mural/webext")));
            candidates.push(("installed sibling", exe_dir.join("webext")));
        }
    }
    candidates.push(("build output", compiled_dir.to_path_buf()));

    for (source, dir) in &candidates {
        if dir.join(WEBEXT_LIBRARY).is_file() {
            let dir = dir.canonicalize().unwrap_or_else(|_| dir.clone());
            log::info!("[runtime] using web-extension dir ({source}): {}", dir.display());
            return Ok(dir);
        }
    }

    let searched = candidates
        .iter()
        .map(|(_, dir)| dir.join(WEBEXT_LIBRARY).display().to_string())
        .collect::<Vec<_>>()
        .join(", ");
    bail!("WebKit web extension `{WEBEXT_LIBRARY}` was not found. Searched: {searched}")
}

pub(crate) fn resolve_webext_dir() -> Result<PathBuf> {
    resolve_webext_dir_for(
        std::env::current_exe().ok().as_deref(),
        std::env::var_os("MURAL_WEBEXT_DIR").map(PathBuf::from),
        Path::new(env!("MURAL_WEBEXT_DIR")),
    )
}

#[cfg(test)]
mod webext_tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mural-runtime-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn resolves_installed_lib_layout_before_build_output() {
        let root = temp_dir("webext");
        let exe = root.join("bin/mural-runtime");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::write(&exe, "").unwrap();
        let installed = root.join("lib/mural/webext");
        std::fs::create_dir_all(&installed).unwrap();
        std::fs::write(installed.join(WEBEXT_LIBRARY), "").unwrap();
        let fallback = root.join("out");
        std::fs::create_dir_all(&fallback).unwrap();
        std::fs::write(fallback.join(WEBEXT_LIBRARY), "").unwrap();
        assert_eq!(resolve_webext_dir_for(Some(&exe), None, &fallback).unwrap(), installed.canonicalize().unwrap());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn environment_override_wins_and_missing_dirs_error() {
        let root = temp_dir("webext-env");
        let env_dir = root.join("override");
        std::fs::create_dir_all(&env_dir).unwrap();
        std::fs::write(env_dir.join(WEBEXT_LIBRARY), "").unwrap();
        assert_eq!(resolve_webext_dir_for(None, Some(env_dir.clone()), &root).unwrap(), env_dir.canonicalize().unwrap());
        assert!(resolve_webext_dir_for(None, None, &root.join("missing")).is_err());
        let _ = std::fs::remove_dir_all(root);
    }
}
use webkit2gtk::WebView;
use webkit2gtk::WebViewExt;

use crate::audio::AudioSnapshot;
use crate::media::MediaSnapshot;
use crate::desktop;
use crate::ipc::{self, IpcCall, IpcRequest, IpcResponse, LeaseGrant, RuntimeStatus};
use crate::lease::LeaseTable;
use crate::settings::Settings;

// Linux signal numbers used to drive pause/resume from a shell watcher
// (`kill -USR1 $(cat <socket>.pid)` to pause, `-USR2` to resume).
const SIGUSR1: i32 = 10;
const SIGUSR2: i32 = 12;
const SIGINT: i32 = 2;
const SIGTERM: i32 = 15;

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
///
/// Playing `<video>`/`<audio>` elements (scene video layers, web wallpapers)
/// and running CSS/Web Animations make WebKit decode and composite frames
/// without rAF, so the ones running are paused too and played again on
/// resume; media that starts playing while paused is held as well.
const PAUSE_SHIM_JS: &str = r#"(function(){
  if (window.__muralCtl) return;
  var origRAF = window.requestAnimationFrame;
  var pending = [];
  var held = [];
  function hold(x){ x.pause(); if (held.indexOf(x) < 0) held.push(x); }
  document.addEventListener('play', function(e){
    if (window.requestAnimationFrame !== origRAF && e.target && e.target.pause) hold(e.target);
  }, true);
  window.__muralCtl = {
    setPaused: function(p){
      if (p) {
        if (window.requestAnimationFrame !== origRAF) return; // already paused
        window.requestAnimationFrame = function(cb){ pending.push(cb); return 0; };
        document.querySelectorAll('video,audio').forEach(function(m){ if (!m.paused) hold(m); });
        if (document.getAnimations) document.getAnimations().forEach(function(a){ if (a.playState === 'running') hold(a); });
      } else {
        if (window.requestAnimationFrame === origRAF) return; // already running
        window.requestAnimationFrame = origRAF;
        var resume = held; held = [];
        resume.forEach(function(x){ try { var r = x.play(); if (r && r.catch) r.catch(function(){}); } catch (e) {} });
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
    /// At least one render-inhibit lease (IPC `inhibit`) is live.
    Lease,
}

impl PauseReason {
    /// Every reason, in the order `status` lists them.
    const ALL: [PauseReason; 4] = [Self::Manual, Self::Fullscreen, Self::Battery, Self::Lease];

    fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Fullscreen => "fullscreen",
            Self::Battery => "battery",
            Self::Lease => "lease",
        }
    }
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
    /// Whether the render-driver ticks frames while unpaused. When false WebKit
    /// drives its own rendering (legacy behaviour); pausing works either way.
    drive_frames: bool,
    /// Target frame rate for the render-driver.
    fps: u32,
    /// The render-driver timer source, present while rendering (not paused).
    driver: Option<glib::SourceId>,
    /// Told each paused state pushed to the page (audio capture follows it).
    pause_listeners: Vec<Box<dyn Fn(bool)>>,
}

impl PauseInner {
    fn new(fps: u32, drive_frames: bool) -> Self {
        Self {
            reasons: std::collections::HashSet::new(),
            applied: false,
            loaded: false,
            drive_frames,
            fps: fps.clamp(1, 240),
            driver: None,
            pause_listeners: Vec::new(),
        }
    }

    /// The paused state to push to the page, when it differs from the state last
    /// pushed. `None` until the page has loaded the shim.
    fn take_transition(&mut self) -> Option<bool> {
        let want = !self.reasons.is_empty();
        if !self.loaded || want == self.applied {
            return None;
        }
        self.applied = want;
        Some(want)
    }
}

impl PauseController {
    fn new(webview: WebView, fps: u32, drive_frames: bool) -> Self {
        Self {
            webview,
            inner: std::rc::Rc::new(std::cell::RefCell::new(PauseInner::new(fps, drive_frames))),
        }
    }

    /// True while any pause reason holds. Audio/media injection is skipped then:
    /// the page is not rendering, so pushing data into it is wasted work.
    fn is_paused(&self) -> bool {
        !self.inner.borrow().reasons.is_empty()
    }

    /// Whether the pause has been pushed to the page (false until it loads).
    fn is_applied(&self) -> bool {
        self.inner.borrow().applied
    }

    fn active_reasons(&self) -> Vec<&'static str> {
        let inner = self.inner.borrow();
        PauseReason::ALL.into_iter().filter(|r| inner.reasons.contains(r)).map(PauseReason::as_str).collect()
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

    /// Call `listener` with every paused state pushed to the page.
    fn on_pause_change(&self, listener: impl Fn(bool) + 'static) {
        let mut inner = self.inner.borrow_mut();
        inner.pause_listeners.push(Box::new(listener));
    }

    /// Render-driver: ticks `webview.queue_draw()` at the target fps so WebKit's
    /// GdkFrameClock keeps producing AND committing frames. On Hyprland a covered
    /// background layer surface stops receiving compositor frame callbacks, so
    /// without this the clock idles and the wallpaper freezes (rendered but never
    /// presented). Driving it ourselves keeps the wallpaper animating regardless
    /// of occlusion, and stopping it on pause lets the GPU go idle.
    fn start_driver(&self) {
        let mut inner = self.inner.borrow_mut();
        if !inner.drive_frames || inner.driver.is_some() {
            return;
        }
        // Cap the driver well below the display refresh: queue_draw at ~165fps
        // submits frames faster than the GPU retires them, spinning an amdgpu
        // driver thread on fence waits. 30fps keeps a background wallpaper smooth
        // without that.
        let driver_fps = inner.fps.min(30).max(1);
        let interval = std::time::Duration::from_millis((1000 / driver_fps).max(1) as u64);
        let wv = self.webview.clone();
        inner.driver = Some(glib::timeout_add_local(interval, move || {
            wv.queue_draw();
            glib::ControlFlow::Continue
        }));
    }

    fn stop_driver(&self) {
        if let Some(id) = self.inner.borrow_mut().driver.take() {
            id.remove();
        }
    }

    /// Push the effective paused state (any reason active) to the page: stop the
    /// render-driver and halt the page's rAF loop when paused; restart both when
    /// resuming.
    fn apply(&self) {
        let Some(want) = self.inner.borrow_mut().take_transition() else { return };
        run_js(
            &self.webview,
            &format!("if(window.__muralCtl)window.__muralCtl.setPaused({want});"),
        );
        if want {
            self.stop_driver();
        } else {
            self.start_driver();
        }
        for listener in &self.inner.borrow().pause_listeners {
            listener(want);
        }
        log::info!("[pause] render {}", if want { "paused" } else { "resumed" });
    }

    /// Called when a page finishes loading: (re)install the shim and reconcile
    /// the pause state onto the fresh page. (The fps cap reaches the page as a
    /// document-start user script, see `install_frame_cap`.)
    fn on_loaded(&self) {
        run_js(&self.webview, PAUSE_SHIM_JS);
        let paused = {
            let mut inner = self.inner.borrow_mut();
            inner.loaded = true;
            inner.applied = false; // fresh page starts unpaused
            !inner.reasons.is_empty()
        };
        // Reconcile the page's pause state, and drive rendering unless paused.
        if paused {
            self.apply();
        } else {
            self.start_driver();
        }
    }
}

#[cfg(test)]
mod pause_tests {
    use super::*;

    #[test]
    fn pause_applies_without_the_render_driver() {
        let mut inner = PauseInner::new(60, false);
        inner.reasons.insert(PauseReason::Manual);
        assert_eq!(inner.take_transition(), None, "nothing to push before the shim loads");
        inner.loaded = true;
        assert_eq!(inner.take_transition(), Some(true));
        assert_eq!(inner.take_transition(), None);
        inner.reasons.clear();
        assert_eq!(inner.take_transition(), Some(false));
    }

    // The page shim: rAF, playing media and running animations stop on pause
    // and come back on resume; media started while paused is held.
    #[test]
    #[ignore = "requires Node.js"]
    fn pause_shim_holds_raf_media_and_animations() {
        let setup = r#"
            const assert=require('node:assert/strict');
            let rafs=0, onPlay;
            const item=(paused,state)=>({paused,playState:state,pause(){this.paused=true;this.playState='paused'},play(){this.paused=false;this.playState='running'}});
            const video=item(false,'running'), idle=item(true,'idle'), anim=item(false,'running'), late=item(true,'idle');
            global.window=global; window.requestAnimationFrame=()=>++rafs;
            global.document={querySelectorAll:()=>[video,idle],getAnimations:()=>[anim],addEventListener:(n,f)=>{if(n==='play')onPlay=f}};
        "#;
        let check = r#"
            const native=window.requestAnimationFrame;
            __muralCtl.setPaused(true);
            window.requestAnimationFrame(()=>{}); assert.equal(rafs,0);
            assert.ok(video.paused && anim.playState==='paused' && idle.paused);
            late.play(); onPlay({target:late}); assert.ok(late.paused, 'media started while paused is held');
            __muralCtl.setPaused(false);
            assert.equal(window.requestAnimationFrame,native); assert.equal(rafs,1, 'stashed callback re-queued');
            assert.ok(!video.paused && anim.playState==='running' && !late.paused);
            assert.ok(idle.paused, 'media paused by the page stays paused');
        "#;
        assert!(std::process::Command::new("node").arg("-e")
            .arg(format!("{setup}{PAUSE_SHIM_JS}{check}")).status().unwrap().success());
    }

    #[test]
    fn ending_a_lease_keeps_a_manual_pause() {
        let mut inner = PauseInner::new(60, true);
        inner.loaded = true;
        inner.reasons.insert(PauseReason::Manual);
        assert_eq!(inner.take_transition(), Some(true));
        inner.reasons.insert(PauseReason::Lease);
        inner.reasons.remove(&PauseReason::Lease);
        assert_eq!(inner.take_transition(), None, "still paused for Manual");
        inner.reasons.insert(PauseReason::Lease);
        inner.reasons.remove(&PauseReason::Manual);
        assert_eq!(inner.take_transition(), None, "still paused for the lease");
    }
}

/// Render-inhibit leases taken over IPC: holds [`PauseReason::Lease`] while any
/// lease is live and ends leases at their deadline with a one-shot glib timer,
/// re-armed for the next deadline after every change.
#[derive(Clone)]
struct RenderInhibit {
    controller: PauseController,
    state: std::rc::Rc<std::cell::RefCell<InhibitState>>,
}

struct InhibitState {
    leases: LeaseTable,
    expiry_timer: Option<glib::SourceId>,
}

impl RenderInhibit {
    fn new(controller: PauseController) -> Self {
        Self {
            controller,
            state: std::rc::Rc::new(std::cell::RefCell::new(InhibitState {
                leases: LeaseTable::new(),
                expiry_timer: None,
            })),
        }
    }

    fn acquire(&self, reason: &str, ttl: u64) -> IpcResponse {
        let taken = self.state.borrow_mut().leases.acquire(reason, ttl, std::time::Instant::now());
        let response = match taken {
            Ok(lease) => {
                log::info!("[lease] {} taken for {}s: {}", lease.token, lease.expires_in, lease.reason);
                IpcResponse::lease(LeaseGrant { token: lease.token, expires_in: lease.expires_in })
            }
            Err(e) => IpcResponse::err(e),
        };
        self.sync();
        response
    }

    fn renew(&self, token: &str, ttl: u64) -> IpcResponse {
        let renewed = self.state.borrow_mut().leases.renew(token, ttl, std::time::Instant::now());
        let response = match renewed {
            Ok(lease) => {
                log::info!("[lease] {} renewed for {}s", lease.token, lease.expires_in);
                IpcResponse::lease(LeaseGrant { token: lease.token, expires_in: lease.expires_in })
            }
            Err(e) => IpcResponse::err(e),
        };
        self.sync();
        response
    }

    fn release(&self, token: &str) -> IpcResponse {
        let released = self.state.borrow_mut().leases.release(token, std::time::Instant::now());
        let response = match released {
            Some(lease) => {
                log::info!("[lease] {} released: {}", lease.token, lease.reason);
                IpcResponse::ok()
            }
            None => IpcResponse::err("unknown token"),
        };
        self.sync();
        response
    }

    fn status(&self, wallpaper: &str, output: Option<&str>) -> RuntimeStatus {
        self.sync();
        RuntimeStatus {
            paused: self.controller.is_applied(),
            reasons: self.controller.active_reasons(),
            leases: self.state.borrow_mut().leases.list(std::time::Instant::now()),
            wallpaper: wallpaper.to_owned(),
            output: output.map(str::to_owned),
            pid: std::process::id(),
        }
    }

    /// Drop expired leases, hold the Lease reason iff any remain, and re-arm
    /// the expiry timer for the earliest remaining deadline.
    fn sync(&self) {
        let now = std::time::Instant::now();
        let (held, next) = {
            let mut state = self.state.borrow_mut();
            for lease in state.leases.expire(now) {
                log::info!("[lease] {} expired: {}", lease.token, lease.reason);
            }
            if let Some(timer) = state.expiry_timer.take() {
                timer.remove();
            }
            (!state.leases.is_empty(), state.leases.next_expiry())
        };
        self.controller.set_reason(PauseReason::Lease, held);
        if let Some(deadline) = next {
            // +1ms: glib rounds the delay down to whole milliseconds.
            let delay = deadline.saturating_duration_since(now) + std::time::Duration::from_millis(1);
            let this = self.clone();
            let timer = glib::timeout_add_local(delay, move || {
                // This source ends by returning Break; sync must not remove it.
                this.state.borrow_mut().expiry_timer = None;
                this.sync();
                glib::ControlFlow::Break
            });
            self.state.borrow_mut().expiry_timer = Some(timer);
        }
    }
}

/// Answer an IPC request that carries a data reply (see `ipc::IpcCall`).
fn answer_call(inhibit: &RenderInhibit, wallpaper: &str, output: Option<&str>, request: IpcRequest) -> IpcResponse {
    match request {
        IpcRequest::Inhibit { reason, ttl } => inhibit.acquire(&reason, ttl),
        IpcRequest::Renew { token, ttl } => inhibit.renew(&token, ttl),
        IpcRequest::Uninhibit { token } => inhibit.release(&token),
        IpcRequest::Status => IpcResponse::status(inhibit.status(wallpaper, output)),
        other => IpcResponse::err(format!("{other:?} takes no reply")),
    }
}

// ── Entry point ───────────────────────────────────────────────────────────────

/// Run the mural-runtime GTK3 application (blocking until the wallpaper stops).
///
/// When `preview` is true the window is shown as a normal floating window
/// instead of being positioned as a desktop background.
pub fn run(
    wallpaper_dir: PathBuf,
    socket_path: PathBuf,
    pid_path: PathBuf,
    monitor_index: u32,
    output: Option<crate::outputs::OutputInfo>,
    preview: bool,
    app_settings: Settings,
) -> Result<()> {
    let audio_enabled = read_manifest_audio_flag(&wallpaper_dir);
    let media_enabled = read_manifest_bool_flag(&wallpaper_dir, "media");
    let entry_url = resolve_entry_url(&wallpaper_dir)?;

    // Write PID file so the Tauri app can find us for SIGSTOP/SIGCONT.
    let _ = std::fs::write(&pid_path, std::process::id().to_string());
    log::info!("[runtime] PID file: {}", pid_path.display());
    log::info!("[runtime] Loading: {}", entry_url);

    // Per-wallpaper compatibility switch: WebKit's DMA-BUF renderer composites
    // some pages as a blank frame (3144707057 Topographic). Each wallpaper runs
    // in its own process, so disabling it here affects only this wallpaper.
    // Must precede GTK/WebKit initialisation.
    if read_manifest_bool_flag(&wallpaper_dir, "disable_dmabuf")
        && std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none()
    {
        log::info!("[runtime] manifest disable_dmabuf: WebKit DMA-BUF renderer off");
        std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
    }

    gtk::init().context("Failed to initialize GTK")?;
    register_wallpaper_scheme(&wallpaper_dir)?;
    if let Ok(root) = wallpaper_dir.canonicalize() {
        crate::media_http::start(&root);
    }

    // Channel for IPC thread → GTK main thread communication.
    #[allow(deprecated)]
    let (ipc_tx, ipc_rx) = glib::MainContext::channel::<IpcRequest>(Priority::DEFAULT);
    // IPC requests answered on the GTK main thread (inhibit, status, ...).
    #[allow(deprecated)]
    let (call_tx, call_rx) = glib::MainContext::channel::<IpcCall>(Priority::DEFAULT);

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
            if let Err(e) = ipc::serve(&socket_path_clone, ipc_tx_clone, call_tx, stop_rx).await {
                log::error!("[ipc] Server error: {}", e);
            }
        });
    });

    // Load the web extension into the web process before any WebView spawns it.
    // The extension receives audio/media data over WebKitUserMessages and
    // evaluates it on the web process's own JS VM, so the runtime never drives the
    // page with `run_javascript` (which deadlocks the UI-process JSC heap under
    // frequent injection — see `run_js`). WebView::new() uses this same default
    // context.
    {
        use webkit2gtk::WebContextExt;
        let webext_dir = resolve_webext_dir()?;
        if let Some(ctx) = webkit2gtk::WebContext::default() {
            ctx.set_web_extensions_directory(&webext_dir.to_string_lossy());
        } else {
            log::error!("[runtime] no default WebContext; audio/media injection will not work");
        }
    }

    // Create the top-level window.
    let window = gtk::Window::new(gtk::WindowType::Toplevel);
    window.set_title("mural-runtime");

    // Position the window — wallpaper mode anchors to screen edges,
    // preview mode just shows a normal resizable floating window.
    if preview {
        window.set_default_size(1280, 720);
        window.set_title("Mural Preview");
    } else {
        desktop::setup_as_wallpaper(&window, monitor_index, output.as_ref());
    }

    // Create and configure the WebView.
    let webview = WebView::new();
    setup_webview(&webview, monitor_index, &entry_url);
    install_web_bootstrap(&webview, &wallpaper_dir);
    install_frame_cap(&webview, app_settings.fps);
    webview.load_uri(&entry_url);
    window.add(&webview);

    // The wallpaper is not a file viewer: refuse drops on the toplevel too, so a
    // file or link dragged over the desktop is never accepted by the runtime.
    window.drag_dest_unset();

    // Pause arbitration: install the render-control shim once each page finishes
    // loading, then reconcile any pause state that accumulated before load.
    // Pausing always works; the fullscreen setting gates only the render-driver
    // (and the occlusion watcher below), so unpaused frames are unchanged.
    let controller = PauseController::new(webview.clone(), app_settings.fps, app_settings.auto_pause_on_fullscreen);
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
    {
        let inhibit = RenderInhibit::new(controller.clone());
        let wallpaper = wallpaper_dir.display().to_string();
        let output_name = output.as_ref().map(|o| o.name.clone());
        #[allow(deprecated)]
        call_rx.attach(None, move |call| {
            let response = answer_call(&inhibit, &wallpaper, output_name.as_deref(), call.request);
            let _ = call.reply.send(response);
            glib::ControlFlow::Continue
        });
    }

    // The tray icon, filled in once its channels exist (below).
    let tray: std::rc::Rc<std::cell::RefCell<Option<ksni::blocking::Handle<crate::tray::MuralTray>>>> =
        Default::default();

    // Pause/resume from a shell watcher or the app: SIGUSR1 pauses, SIGUSR2
    // resumes. (Not SIGSTOP: a stopped process cannot answer the tray.)
    for (sig, paused) in [(SIGUSR1, true), (SIGUSR2, false)] {
        let ctl = controller.clone();
        let tray = tray.clone();
        glib::unix_signal_add_local(sig, move || {
            ctl.set_reason(PauseReason::Manual, paused);
            if let Some(handle) = tray.borrow().as_ref() {
                crate::tray::set_paused(handle, paused);
            }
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
    if !preview {
        *tray.borrow_mut() =
            crate::tray::start(wallpaper_title(&wallpaper_dir), pause_tx.clone(), ipc_tx.clone());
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
        {
            let handle = handle.clone();
            controller.on_pause_change(move |paused| handle.set_paused(paused));
        }
        let audio_gain = read_manifest_audio_gain(&wallpaper_dir);
        log::info!("[audio] gain mode: {}", audio_gain.as_str());
        let webview_audio = webview.clone();
        let audio_ctl = controller.clone();
        let log_tick = std::rc::Rc::new(std::cell::Cell::new(0u32));
        glib::timeout_add_local(std::time::Duration::from_millis(33), move || {
            if audio_ctl.is_paused() {
                return glib::ControlFlow::Continue;
            }
            let snap = snapshot.lock().unwrap().clone();
            let tick = log_tick.get();
            if tick % 150 == 0 {
                // Log actual audio values every ~5 seconds to diagnose reactivity drift.
                log::info!(
                    "[audio] bass={:.3} mid={:.3} high={:.3} amp={:.3}",
                    snap.normalized.bass, snap.normalized.mid, snap.normalized.high, snap.normalized.amplitude
                );
            }
            log_tick.set(tick.wrapping_add(1));
            // Fire-and-forget: no result callback (see run_js) so the UI process
            // never marshals a JSCValue and can't deadlock on the JSC heap.
            run_js(&webview_audio, &build_audio_js(&snap, audio_gain));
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
        let media_ctl = controller.clone();
        let last_track = std::rc::Rc::new(std::cell::RefCell::new(String::new()));
        // A (re)loaded page has lost the full object (lyrics included), so treat
        // the next tick as a track change and resend everything.
        {
            let last_track = last_track.clone();
            webview.connect_load_changed(move |_, event| {
                if event == webkit2gtk::LoadEvent::Finished {
                    last_track.borrow_mut().clear();
                }
            });
        }
        glib::timeout_add_local(std::time::Duration::from_millis(250), move || {
            if media_ctl.is_paused() {
                return glib::ControlFlow::Continue;
            }
            let snap = snapshot.lock().unwrap().clone();
            let pos = snap.current_position();
            let idx = snap.current_lyric_index(pos);
            let track_changed = *last_track.borrow() != snap.track_id;
            if track_changed {
                *last_track.borrow_mut() = snap.track_id.clone();
            }
            // Local album art (file://, used by Firefox/Chromium/Spotify) cannot be
            // loaded from the confined mural-wp:// origin, so publish it through
            // the scheme's dedicated art route instead.
            let mut snap = snap;
            snap.art_url = publish_local_art(&snap.art_url);
            // Fire-and-forget (see run_js): no JSCValue result on the UI process.
            run_js(&webview_media, &build_media_js(&snap, pos, idx, track_changed));
            glib::ControlFlow::Continue
        });
    }

    // SIGTERM/SIGINT (systemctl stop, the app's kill path, Ctrl-C) must run the
    // same cleanup as an IPC stop: quit the main loop so the tail below stops
    // audio capture and removes the socket and PID files. Without this, the
    // default signal action exits immediately and leaves both files behind.
    for sig in [SIGTERM, SIGINT] {
        glib::unix_signal_add_local(sig, move || {
            log::info!("[runtime] signal {sig}: shutting down");
            gtk::main_quit();
            glib::ControlFlow::Break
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

/// Build the document-start bootstrap for `type: "web"` wallpapers.
///
/// Shader and scene wallpapers run inside generated harness pages that define
/// `window.MuralConfig` / `window.MuralAudio` themselves. A web wallpaper is the
/// author's own HTML loaded verbatim, so without this nothing defined the
/// documented APIs: `MuralConfig` was undefined and `MuralAudio` only appeared
/// if the page happened to create it, which silently killed audio reactivity.
///
/// Property values come from the `default` of each property in `mural.json`,
/// which is where the app persists the user's current values.
fn build_web_bootstrap_js(manifest: &serde_json::Value) -> String {
    let mut props = serde_json::Map::new();
    if let Some(defs) = manifest.get("properties").and_then(|p| p.as_object()) {
        for (name, def) in defs {
            if let Some(v) = def.get("default") {
                props.insert(name.clone(), v.clone());
            }
        }
    }
    let color_keys: Vec<_> = manifest["properties"].as_object().into_iter().flatten()
        .filter(|(_, def)| def["type"] == "color").map(|(name, _)| name).collect();
    let audio_enabled = manifest["audio"].as_bool().unwrap_or(false);
    let colors_json = serde_json::json!(color_keys);
    let numeric_keys: Vec<_> = manifest["properties"].as_object().into_iter().flatten()
        .filter(|(_, def)| def["type"] == "select" && def["numeric"] == true).map(|(name, _)| name).collect();
    let numerics_json = serde_json::json!(numeric_keys);
    let props_json = serde_json::Value::Object(props).to_string();
    format!(
        r#"(function () {{
  if (window.__muralBootstrapped) return;
  window.__muralBootstrapped = true;
  var props = {props_json};
  var colors = new Set({colors_json});
  var numerics = new Set({numerics_json});
  function deliverWE(names) {{
    var listener = window.wallpaperPropertyListener;
    if (!listener || typeof listener.applyUserProperties !== 'function') return;
    var batch = Object.create(null);
    names.forEach(function (name) {{
      var v = props[name];
      if (colors.has(name) && /^#[0-9a-f]{{6}}$/i.test(v))
        v = v.slice(1).match(/../g).map(function (c) {{ return parseInt(c,16)/255; }}).join(' ');
      else if (numerics.has(name) && v !== '' && isFinite(v)) v = Number(v);
      batch[name] = {{ value: v }};
    }});
    if (names.length) listener.applyUserProperties(batch);
  }}
  window.addEventListener('load', function () {{ setTimeout(function () {{ deliverWE(Object.keys(props)); }}, 0); }}, {{once:true}});
  var listeners = {{}};
  window.MuralConfig = {{
    properties: props,
    onPropertyChange: function (name, cb) {{
      (listeners[name] = listeners[name] || []).push(cb);
      return function () {{
        listeners[name] = (listeners[name] || []).filter(function (f) {{ return f !== cb; }});
      }};
    }}
  }};
  // Default hook: idempotent, no listeners. Pages may replace or wrap it.
  var baseSet = function (name, value) {{ props[name] = value; }};
  window.__muralSetProperty = baseSet;
  window.__muralApplyProperty = function (name, value) {{
    props[name] = value;
    (listeners[name] || []).forEach(function (f) {{ try {{ f(value); }} catch (e) {{ console.error(e); }} }});
    deliverWE([name]);
    if (typeof window.__muralSetProperty === 'function' && window.__muralSetProperty !== baseSet) {{
      window.__muralSetProperty(name, value);
    }}
  }};
  // WE always defines its media-integration registrations; pages call them
  // unguarded at load (1509243786 throws inside applyUserProperties without
  // them, so its background never applies). Nothing is delivered yet.
  ['Status','Properties','Thumbnail','Playback','Timeline'].forEach(function (k) {{
    var name = 'wallpaperRegisterMedia' + k + 'Listener';
    if (typeof window[name] !== 'function') window[name] = function () {{}};
  }});
  if ({audio_enabled}) {{
    var weListener = null;
    window.wallpaperRegisterAudioListener = function (listener) {{
      weListener = typeof listener === 'function' ? listener : null;
    }};
    window.__muralPublishWebAudio = function (bands) {{
      if (!weListener) return;
      // Our analyzer is mono with 32 bins; duplicate adjacent bins and channels.
      var packet = new Array(128);
      for (var i=0; i<64; i++) packet[i] = packet[64+i] = bands[i >> 1];
      try {{ weListener(packet); }} catch (error) {{ console.error(error); }}
    }};
  }}
  if (!window.MuralAudio) {{
    window.MuralAudio = {{ enabled: false, gain: 'auto', bass: 0, mid: 0, high: 0, amplitude: 0, bands: new Array(32).fill(0),
      raw: {{ bass: 0, mid: 0, high: 0, amplitude: 0, bands: new Array(32).fill(0) }} }};
  }}
  if (!window.MuralMedia) {{
    window.MuralMedia = {{ playing: false, title: '', artist: '', album: '', artUrl: '', trackId: '',
      position: 0, duration: 0, hasLyrics: false, lyrics: {{ lines: [], index: -1, current: '' }} }};
  }}
}})();"#
    )
}

#[cfg(test)]
mod web_property_tests {
    use super::build_web_bootstrap_js;

    // Exercise the generated page script, including the document-load ordering.
    #[test]
    #[ignore = "requires Node.js"]
    fn wallpaper_engine_listener_gets_saved_values_and_live_updates() {
        let manifest = serde_json::json!({"properties": {
            "size": {"type":"slider", "default":48},
            "ink": {"type":"color", "default":"#ff0000"},
            "mode": {"type":"select", "default":"1", "numeric":true},
            "name": {"type":"select", "default":"1"}
        }});
        let bootstrap = build_web_bootstrap_js(&manifest);
        let setup = "global.window=global; let load,task; global.addEventListener=(n,f)=>{if(n==='load')load=f}; global.setTimeout=f=>task=f;";
        let check = r#"
            const assert=require('node:assert/strict'); let packets=[];
            load(); window.wallpaperPropertyListener={applyUserProperties:p=>packets.push(p)}; task();
            assert.equal(packets.length,1); assert.equal(packets[0].size.value,48);
            assert.equal(packets[0].ink.value,'1 0 0');
            assert.strictEqual(packets[0].mode.value,1); assert.strictEqual(packets[0].name.value,'1');
            assert.equal(typeof wallpaperRegisterMediaPropertiesListener,'function');
            assert.equal(MuralConfig.properties.ink,'#ff0000');
            __muralApplyProperty('size',32); assert.equal(packets[1].size.value,32);
            assert.deepEqual(Object.keys(packets[1]),['size']);
        "#;
        assert!(std::process::Command::new("node").arg("-e")
            .arg(format!("{setup}{bootstrap}{check}")).status().unwrap().success());
    }
}

/// Register the web-wallpaper bootstrap as a document-start user script so it
/// runs before any page script, on every (re)load. User scripts are installed
/// by WebKit in the web process, so this does not touch the UI-process JSC heap.
fn install_web_bootstrap(webview: &WebView, wallpaper_dir: &Path) {
    use webkit2gtk::{UserContentInjectedFrames, UserContentManagerExt, UserScript, UserScriptInjectionTime};
    let Ok(text) = std::fs::read_to_string(wallpaper_dir.join("mural.json")) else { return };
    let Ok(manifest) = serde_json::from_str::<serde_json::Value>(&text) else { return };
    let is_web = manifest["type"].as_str().unwrap_or("web") == "web";
    // Scene and shader harnesses need only the media base (their video layers
    // stream from media_http); the WE property/audio shims are for web pages.
    let source = if is_web {
        format!(
            "{}{}{}",
            crate::media_http::bootstrap_js(),
            crate::media_http::WEB_MEDIA_REWRITE_JS,
            build_web_bootstrap_js(&manifest)
        )
    } else {
        crate::media_http::bootstrap_js()
    };
    if source.is_empty() {
        return;
    }
    let Some(ucm) = webview.user_content_manager() else {
        log::error!("[runtime] no UserContentManager; MuralConfig will be unavailable");
        return;
    };
    let script = UserScript::new(
        &source,
        UserContentInjectedFrames::TopFrame,
        UserScriptInjectionTime::Start,
        &[],
        &[],
    );
    ucm.add_script(&script);
    log::info!("[runtime] installed web bootstrap (MuralConfig/MuralAudio)");
}

/// Hand the fps setting to the page before any of its scripts run: the shader
/// and scene harnesses skip requestAnimationFrame callbacks that come sooner
/// than `1000 / window.__muralFps` ms. 0 (uncapped) installs nothing.
fn install_frame_cap(webview: &WebView, fps: u32) {
    use webkit2gtk::{
        UserContentInjectedFrames, UserContentManagerExt, UserScript, UserScriptInjectionTime,
    };
    if fps == 0 {
        return;
    }
    let Some(ucm) = webview.user_content_manager() else {
        return;
    };
    let script = UserScript::new(
        &format!("window.__muralFps = {fps};"),
        UserContentInjectedFrames::TopFrame,
        UserScriptInjectionTime::Start,
        &[],
        &[],
    );
    ucm.add_script(&script);
}

fn setup_webview(webview: &WebView, _monitor_index: u32, entry_url: &str) {
    use webkit2gtk::SettingsExt;

    // Wallpaper content is untrusted. It is served by mural-wp://, whose handler
    // canonicalizes every requested path under this wallpaper's directory.
    let settings = WebViewExt::settings(webview).unwrap_or_else(webkit2gtk::Settings::new);
    settings.set_enable_javascript(true);
    settings.set_enable_webgl(true);
    settings.set_allow_file_access_from_file_urls(false);
    settings.set_allow_universal_access_from_file_urls(false);
    // Debugging aid (e.g. the we-corpus harness): print the page's console,
    // including shader compile errors, to stdout.
    if std::env::var_os("MURAL_RUNTIME_CONSOLE").is_some_and(|v| v == "1") {
        settings.set_enable_write_console_messages_to_stdout(true);
    }
    webview.set_settings(&settings);

    // Log load failures.
    webview.connect_load_failed(|_, _, uri, err| {
        log::error!("[webview] Load failed for '{}': {}", uri, err);
        false
    });

    // ── Refuse dropped files and links ────────────────────────────────────────
    //
    // WebKitWebView installs itself as a GTK drag destination, so dropping a
    // file or URL onto the desktop made the wallpaper navigate to it and
    // "preview" it — replacing the wallpaper until reload. Two layers stop it:
    //
    // 1. Remove the widget's drag destination entirely, so the drop is never
    //    accepted in the first place and falls through to the desktop.
    // 2. Refuse any navigation away from the wallpaper entry URL as a backstop
    //    (covers link clicks, window.open, and any drop path GTK still lets
    //    through). In-page navigation to the same document stays allowed.
    webview.drag_dest_unset();
    webview.connect_drag_drop(|_, _, _, _, _| true); // handled: do nothing
    webview.connect_drag_motion(|_, ctx, _, _, time| {
        ctx.drag_status(gtk::gdk::DragAction::empty(), time);
        true
    });

    // A right click must not open WebKit's browser menu (Back, Reload, ...) over
    // the desktop. This stops only the native menu: the page still receives its
    // mouse and `contextmenu` events, so a wallpaper can draw a menu of its own.
    webview.connect_context_menu(|_, _, _, _| true); // handled: show nothing

    let entry = entry_url.to_string();
    webview.connect_decide_policy(move |_, decision, decision_type| {
        use webkit2gtk::{
            NavigationPolicyDecisionExt, PolicyDecisionExt, PolicyDecisionType, URIRequestExt,
        };
        match decision_type {
            PolicyDecisionType::NavigationAction | PolicyDecisionType::NewWindowAction => {
                let uri = decision
                    .clone()
                    .downcast::<webkit2gtk::NavigationPolicyDecision>()
                    .ok()
                    .and_then(|d| d.navigation_action())
                    .and_then(|a| a.request())
                    .and_then(|r| r.uri())
                    .map(|s| s.to_string());
                let Some(uri) = uri else { return false };
                if uri == entry || uri.starts_with(&format!("{entry}#")) {
                    return false; // allow the wallpaper itself
                }
                log::warn!("[webview] blocked navigation to '{uri}' (drops/links are ignored)");
                decision.ignore();
                true
            }
            _ => false,
        }
    });
}

// ── IPC message dispatch ──────────────────────────────────────────────────────

fn handle_ipc(webview: &WebView, _window: &gtk::Window, controller: &PauseController, msg: IpcRequest) {
    match msg {
        IpcRequest::SetPaused { paused } => {
            controller.set_reason(PauseReason::Manual, paused);
        }

        IpcRequest::SetProperty { name, value } => {
            // Web wallpapers get `__muralApplyProperty` from the bootstrap (updates
            // MuralConfig, fires onPropertyChange listeners, then any page-defined
            // `__muralSetProperty`). Shader/scene harnesses define their own
            // `__muralSetProperty`, which already does all of that.
            let js = format!(
                "(function(n, v) {{ \
                   if (typeof window.__muralApplyProperty === 'function') window.__muralApplyProperty(n, v); \
                   else if (typeof window.__muralSetProperty === 'function') window.__muralSetProperty(n, v); \
                 }})({}, {});",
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
                "if (!window.MuralAudio || !window.MuralAudio.bands) {{ \
           window.MuralAudio = {{ enabled: true, bass: 0, mid: 0, high: 0, amplitude: 0, bands: new Array(32).fill(0) }}; \
         }} \
         {{ \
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

        IpcRequest::Inhibit { .. } | IpcRequest::Renew { .. } | IpcRequest::Uninhibit { .. } | IpcRequest::Status => {
            // These arrive as an IpcCall (answer_call); nothing sends them here.
            log::warn!("[ipc] {msg:?} needs a reply channel; ignored");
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

/// How `MuralAudio`'s primary levels are scaled (manifest `audio_gain`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AudioGain {
    /// Normalised against the recent peak: independent of system volume.
    Auto,
    /// Fixed analysis gain: levels follow the system volume.
    Fixed,
}

impl AudioGain {
    fn from_manifest(v: &serde_json::Value) -> Self {
        match v["audio_gain"].as_str() {
            Some("fixed") => Self::Fixed,
            _ => Self::Auto,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Fixed => "fixed",
        }
    }
}

fn read_manifest_audio_gain(wallpaper_dir: &Path) -> AudioGain {
    std::fs::read_to_string(wallpaper_dir.join("mural.json"))
        .ok()
        .and_then(|c| serde_json::from_str::<serde_json::Value>(&c).ok())
        .map(|v| AudioGain::from_manifest(&v))
        .unwrap_or(AudioGain::Auto)
}

fn js_array(v: &[f32]) -> String {
    v.iter().map(|b| b.to_string()).collect::<Vec<_>>().join(",")
}

fn build_audio_js(snap: &AudioSnapshot, gain: AudioGain) -> String {
    let raw = &snap.raw;
    let primary = match gain {
        AudioGain::Auto => &snap.normalized,
        AudioGain::Fixed => raw,
    };
    let (bass, mid, high, amp, bands) =
        (primary.bass, primary.mid, primary.high, primary.amplitude, &primary.bands);
    format!(
        "(function(){{var A=window.MuralAudio; \
           if (!A || !A.bands) {{ A = window.MuralAudio = {{ bands: new Array(32).fill(0) }}; }} \
           if (!A.raw) A.raw = {{ bands: new Array(32).fill(0) }}; \
           A.enabled = true; A.gain = '{gain}'; \
           A.bass = {bass}; A.mid = {mid}; A.high = {high}; A.amplitude = {amp}; \
           A.raw.bass = {rbass}; A.raw.mid = {rmid}; A.raw.high = {rhigh}; A.raw.amplitude = {ramp}; \
           var b = [{bands_js}], r = [{raw_js}]; \
           for (var i = 0; i < 32; i++) {{ A.bands[i] = b[i] || 0; A.raw.bands[i] = r[i] || 0; }} \
           if (window.__muralPublishWebAudio) window.__muralPublishWebAudio(A.bands); \
         }})();",
        gain = gain.as_str(),
        bands_js = js_array(bands),
        raw_js = js_array(&raw.bands),
        rbass = raw.bass,
        rmid = raw.mid,
        rhigh = raw.high,
        ramp = raw.amplitude,
    )
}

#[cfg(test)]
mod audio_gain_tests {
    use super::*;

    #[test]
    fn manifest_gain_defaults_to_auto() {
        assert_eq!(AudioGain::from_manifest(&serde_json::json!({})), AudioGain::Auto);
        assert_eq!(AudioGain::from_manifest(&serde_json::json!({"audio_gain": "bogus"})), AudioGain::Auto);
        assert_eq!(AudioGain::from_manifest(&serde_json::json!({"audio_gain": "fixed"})), AudioGain::Fixed);
    }

    #[test]
    #[ignore = "requires Node.js"]
    fn we_audio_callback_receives_mirrored_mono_bins() {
        let mut snap = AudioSnapshot::default();
        for (i, v) in snap.raw.bands.iter_mut().enumerate() { *v = i as f32 / 32.0; }
        let boot = build_web_bootstrap_js(&serde_json::json!({"audio":true}));
        let tick = build_audio_js(&snap, AudioGain::Fixed);
        let js = format!("global.window=global; global.addEventListener=()=>{{}}; {boot} let packets=[]; wallpaperRegisterAudioListener(a=>packets.push(a)); {tick} const assert=require('assert').strict; assert.equal(packets.length,1); assert.equal(packets[0].length,128); for(let i=0;i<128;i++)assert.equal(packets[0][i],((i%64)>>1)/32);");
        assert!(std::process::Command::new("node").arg("-e").arg(js).status().unwrap().success());
    }

    #[test]
    fn fixed_gain_publishes_raw_levels_as_primary() {
        let mut snap = AudioSnapshot::default();
        snap.normalized.bass = 0.9;
        snap.raw.bass = 0.02;
        let auto = build_audio_js(&snap, AudioGain::Auto);
        assert!(auto.contains("A.bass = 0.9;") && auto.contains("A.raw.bass = 0.02;") && auto.contains("A.gain = 'auto'"));
        let fixed = build_audio_js(&snap, AudioGain::Fixed);
        assert!(fixed.contains("A.bass = 0.02;") && fixed.contains("A.gain = 'fixed'"));
    }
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

    // Per-tick update (no track change): patch only the fields that change with
    // playback, in place. Re-sending the FULL object — including the entire
    // lyrics array — on every 250ms tick is a large `run_javascript` payload that
    // stalls the WebKit web process while the wallpaper surface is occluded,
    // which freezes the render loop within seconds. The page reads these fields
    // live each frame, so an in-place patch is sufficient; the heavy lyrics array
    // is only resent on a track change (below).
    if !track_changed {
        // All scalar fields ride every tick (cheap); only the heavy lyrics.lines
        // array is reserved for the track-change branch below. Sending the
        // scalars every tick means the now-playing card shows correctly even if
        // the one track-change message was missed (e.g. before the web extension
        // finished loading).
        return format!(
            "if(window.MuralMedia){{var m=window.MuralMedia;\
             m.playing={playing};m.position={pos};m.duration={duration};\
             m.title={title};m.artist={artist};m.album={album};m.artUrl={art};m.trackId={tid};\
             m.hasLyrics={has_lyrics};\
             if(m.lyrics){{m.lyrics.index={index};m.lyrics.current={current};}}}}",
            playing = snap.playing,
            pos = pos,
            duration = snap.duration,
            title = serde_json::to_string(&snap.title).unwrap(),
            artist = serde_json::to_string(&snap.artist).unwrap(),
            album = serde_json::to_string(&snap.album).unwrap(),
            art = serde_json::to_string(&snap.art_url).unwrap(),
            tid = serde_json::to_string(&snap.track_id).unwrap(),
            has_lyrics = !snap.lyrics.is_empty(),
            index = index,
            current = serde_json::to_string(&current).unwrap(),
        );
    }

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
    // Reached only on a track change: send the full object (incl. lyrics) once
    // and fire the change event so the wallpaper can react to the new song.
    format!(
        "window.MuralMedia = {obj}; try {{ window.dispatchEvent(new CustomEvent('muralmediachange')); }} catch(e) {{}}"
    )
}

fn read_manifest_audio_flag(wallpaper_dir: &Path) -> bool {
    read_manifest_bool_flag(wallpaper_dir, "audio")
}

/// The wallpaper's `mural.json` title, else its directory name.
fn wallpaper_title(wallpaper_dir: &Path) -> String {
    std::fs::read_to_string(wallpaper_dir.join("mural.json"))
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .and_then(|v| v["title"].as_str().map(str::to_owned))
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| {
            wallpaper_dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
        })
}

fn read_manifest_bool_flag(wallpaper_dir: &Path, key: &str) -> bool {
    let path = wallpaper_dir.join("mural.json");
    let Ok(content) = std::fs::read_to_string(&path) else { return false; };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&content) else { return false; };
    v[key].as_bool().unwrap_or(false)
}

/// Evaluate `script` in the page by handing it to the web extension over a
/// WebKitUserMessage, instead of `webkit_web_view_run_javascript`.
///
/// `run_javascript` (in any form, even with a NULL result callback) touches the
/// UI process's JavaScriptCore heap to marshal the call/result. Doing that tens
/// of times a second (audio/media injection) intermittently deadlocks the GTK
/// main thread in `JSC::Heap::acquireAccessSlow` and freezes the wallpaper until
/// restart — proven by gdb backtraces of frozen instances. A user message is
/// pure IPC (a GVariant string); the extension (webext/mural_webext.c) evaluates
/// it on the *web* process's own VM, where normal page script runs. No
/// cross-heap marshalling on the UI thread, so no deadlock. A NULL callback makes
/// it fire-and-forget (we never need a reply).
fn run_js(webview: &WebView, script: &str) {
    use glib::translate::ToGlibPtr;
    let payload = script.to_variant();
    let message = webkit2gtk::UserMessage::new("mural-eval", Some(&payload));
    unsafe {
        webkit2gtk::ffi::webkit_web_view_send_message_to_page(
            webview.to_glib_none().0,
            message.to_glib_none().0,
            std::ptr::null_mut(),
            None,
            std::ptr::null_mut(),
        );
    }
}

// ── Entry URL resolution ──────────────────────────────────────────────────────

/// Determine the mural-wp:// URL to load in the WebView from the wallpaper directory.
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

    let relative = entry_path
        .strip_prefix(wallpaper_dir)
        .context("wallpaper entry escaped its directory")?;
    Ok(wallpaper_uri(relative))
}

const WALLPAPER_SCHEME: &str = "mural-wp";

fn wallpaper_uri(relative: &Path) -> String {
    // Entries originate in mural.json and may contain spaces. Percent-encode
    // conservatively; the scheme request handler decodes this exact subset.
    let path = relative.to_string_lossy().replace('%', "%25").replace(' ', "%20").replace('#', "%23").replace('?', "%3F");
    format!("{WALLPAPER_SCHEME}://wallpaper/{path}")
}

fn decode_wallpaper_path(path: &str) -> Option<PathBuf> {
    let mut bytes = Vec::with_capacity(path.len());
    let input = path.trim_start_matches('/').as_bytes();
    let mut i = 0;
    while i < input.len() {
        if input[i] == b'%' && i + 3 <= input.len() {
            let hex = std::str::from_utf8(&input[i + 1..i + 3]).ok()?;
            bytes.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            bytes.push(input[i]);
            i += 1;
        }
    }
    let text = String::from_utf8(bytes).ok()?;
    let path = PathBuf::from(text);
    (!path.is_absolute() && !path.components().any(|c| matches!(c, std::path::Component::ParentDir))).then_some(path)
}

pub(crate) fn confined_wallpaper_path(root: &Path, request_path: &str) -> Option<PathBuf> {
    let relative = decode_wallpaper_path(request_path)?;
    if let Some(candidate) = root.join(&relative).canonicalize().ok().filter(|c| c.starts_with(root)) {
        return Some(candidate);
    }
    // Wallpapers are authored on Windows, whose filesystem ignores case:
    // 904034085 loads "audioHistory.js" for its audiohistory.js. Match each
    // component case-insensitively; the result is still confined to root.
    if let Some(candidate) = resolve_case_insensitive(root, &relative)
        .and_then(|p| p.canonicalize().ok())
        .filter(|c| c.starts_with(root))
    {
        return Some(candidate);
    }
    // Harnesses generated before mural-wp:// embed absolute paths, which arrive
    // as `/home/.../wallpaper/x.png`. Accept them only if they still resolve
    // inside this wallpaper, so old harnesses keep working until regenerated.
    let candidate = Path::new("/").join(&relative).canonicalize().ok()?;
    candidate.starts_with(root).then_some(candidate)
}

/// Walk `relative` under `root`, matching each component against the real
/// directory entries ignoring ASCII case. Exact matches win; `..` and other
/// non-normal components are refused.
fn resolve_case_insensitive(root: &Path, relative: &Path) -> Option<PathBuf> {
    let mut at = root.to_path_buf();
    for comp in relative.components() {
        let std::path::Component::Normal(name) = comp else { return None };
        let exact = at.join(name);
        if exact.exists() {
            at = exact;
            continue;
        }
        let want = name.to_str()?;
        let found = std::fs::read_dir(&at).ok()?.flatten()
            .find(|e| e.file_name().to_str().is_some_and(|n| n.eq_ignore_ascii_case(want)))?;
        at = found.path();
    }
    Some(at)
}

fn wallpaper_mime(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase().as_str() {
        "html" | "htm" => "text/html", "css" => "text/css", "js" | "mjs" => "text/javascript",
        "json" => "application/json", "wasm" => "application/wasm", "glsl" | "frag" | "vert" => "text/plain",
        "png" => "image/png", "jpg" | "jpeg" => "image/jpeg", "webp" => "image/webp",
        "mp4" => "video/mp4", "webm" => "video/webm", "mp3" => "audio/mpeg", "ogg" => "audio/ogg",
        "woff2" => "font/woff2", _ => "application/octet-stream",
    }
}

/// Register a per-runtime, same-origin scheme before creating the WebView.
/// Canonicalization rejects traversal and symlinks that escape the wallpaper.
fn register_wallpaper_scheme(wallpaper_dir: &Path) -> Result<()> {
    use webkit2gtk::{SecurityManagerExt, URISchemeRequestExt, WebContextExt};

    let root = wallpaper_dir.canonicalize()
        .with_context(|| format!("Failed to canonicalize wallpaper directory '{}'", wallpaper_dir.display()))?;
    let context = webkit2gtk::WebContext::default().context("No default WebContext")?;
    let security = context.security_manager().context("No WebKit security manager")?;
    security.register_uri_scheme_as_secure(WALLPAPER_SCHEME);
    security.register_uri_scheme_as_cors_enabled(WALLPAPER_SCHEME);
    context.register_uri_scheme(WALLPAPER_SCHEME, move |request| {
        // Every request must be finished, or the page waits on it forever.
        let fail = |request: &webkit2gtk::URISchemeRequest, msg: &str| {
            let mut err = glib::Error::new(gtk::gio::IOErrorEnum::NotFound, msg);
            request.finish_error(&mut err);
        };
        let Some(path) = request.path() else {
            fail(request, "missing path");
            return;
        };
        if path.as_str() == ART_ROUTE {
            match read_current_art() {
                Some((bytes, mime)) => {
                    let stream = gtk::gio::MemoryInputStream::from_bytes(&glib::Bytes::from_owned(bytes));
                    request.finish(&stream, -1, Some(mime));
                }
                None => fail(request, "no art"),
            }
            return;
        }
        let Some(file) = confined_wallpaper_path(&root, path.as_str()) else {
            log::warn!("[webview] rejected wallpaper URI path: {path}");
            fail(request, "not found");
            return;
        };
        let Ok(bytes) = std::fs::read(&file) else {
            log::warn!("[webview] failed to read wallpaper resource: {}", file.display());
            fail(request, "unreadable");
            return;
        };
        let stream = gtk::gio::MemoryInputStream::from_bytes(&glib::Bytes::from_owned(bytes));
        request.finish(&stream, -1, Some(wallpaper_mime(&file)));
    });
    Ok(())
}

/// Scheme path that serves the current track's local album art, and nothing else.
const ART_ROUTE: &str = "/__mural/art";
const MAX_ART_BYTES: u64 = 8 * 1024 * 1024;

/// The single local file currently exposed through `ART_ROUTE`.
static CURRENT_ART: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);

/// Rewrite a `file://` art URL to the scheme's art route and remember the file.
/// Other URLs (https, data) pass through untouched.
fn publish_local_art(art_url: &str) -> String {
    let Some(path) = art_url.strip_prefix("file://") else {
        return art_url.to_string();
    };
    let path = decode_wallpaper_path(path)
        .map(|p| Path::new("/").join(p))
        .unwrap_or_default();
    let mut cur = CURRENT_ART.lock().unwrap();
    *cur = Some(path);
    // A changing query string makes the page refetch when the track changes.
    let mut h: u64 = 1469598103934665603;
    for b in art_url.bytes() {
        h = (h ^ b as u64).wrapping_mul(1099511628211);
    }
    format!("{WALLPAPER_SCHEME}://wallpaper{ART_ROUTE}?v={h:x}")
}

/// Read the published art file if it is a real image of reasonable size.
/// Sniffing magic bytes (MPRIS art files often have no extension) means the
/// route can never be used to read arbitrary non-image files.
fn read_current_art() -> Option<(Vec<u8>, &'static str)> {
    let path = CURRENT_ART.lock().unwrap().clone()?;
    if std::fs::metadata(&path).ok()?.len() > MAX_ART_BYTES {
        return None;
    }
    let bytes = std::fs::read(&path).ok()?;
    let mime = sniff_image(&bytes)?;
    Some((bytes, mime))
}

fn sniff_image(b: &[u8]) -> Option<&'static str> {
    if b.starts_with(&[0x89, b'P', b'N', b'G']) {
        Some("image/png")
    } else if b.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if b.len() > 12 && &b[0..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        Some("image/webp")
    } else if b.starts_with(b"GIF8") {
        Some("image/gif")
    } else {
        None
    }
}

#[cfg(test)]
mod art_tests {
    use super::*;

    #[test]
    fn only_images_are_served_and_urls_are_rewritten() {
        assert_eq!(sniff_image(b"\x89PNG\r\n"), Some("image/png"));
        assert_eq!(sniff_image(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("image/jpeg"));
        assert_eq!(sniff_image(b"ssh-rsa AAAA"), None);
        assert_eq!(publish_local_art("https://x/y.jpg"), "https://x/y.jpg");
        let u = publish_local_art("file:///tmp/cover%20art");
        assert!(u.starts_with("mural-wp://wallpaper/__mural/art?v="));
        assert_eq!(*CURRENT_ART.lock().unwrap(), Some(PathBuf::from("/tmp/cover art")));
    }
}

#[cfg(test)]
mod wallpaper_scheme_tests {
    use super::*;

    #[test]
    fn confines_paths_and_rejects_symlink_escapes() {
        let root = std::env::temp_dir().join(format!("mural-scheme-{}", std::process::id()));
        let outside = root.with_extension("outside");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("ok.html"), "ok").unwrap();
        std::fs::write(&outside, "secret").unwrap();
        assert_eq!(confined_wallpaper_path(&root, "/ok.html"), Some(root.join("ok.html").canonicalize().unwrap()));
        assert!(confined_wallpaper_path(&root, "/../outside").is_none());
        // Windows-authored references ignore case.
        assert_eq!(confined_wallpaper_path(&root, "/OK.Html"), Some(root.join("ok.html").canonicalize().unwrap()));
        // Legacy absolute paths: inside the root is allowed, outside is not.
        let abs = root.join("ok.html").canonicalize().unwrap();
        assert_eq!(confined_wallpaper_path(&root, abs.to_str().unwrap()), Some(abs.clone()));
        assert!(confined_wallpaper_path(&root, outside.to_str().unwrap()).is_none());
        #[cfg(unix)] {
            std::os::unix::fs::symlink(&outside, root.join("escape")).unwrap();
            assert!(confined_wallpaper_path(&root, "/escape").is_none());
            assert!(confined_wallpaper_path(&root, "/ESCAPE").is_none());
        }
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_file(&outside);
    }

    #[test]
    fn decodes_trailing_escape_and_round_trips() {
        assert_eq!(decode_wallpaper_path("/a%20b.html"), Some(PathBuf::from("a b.html")));
        assert_eq!(decode_wallpaper_path("/x%23"), Some(PathBuf::from("x#")));
        let uri = wallpaper_uri(Path::new("dir/my file#1.html"));
        let path = uri.strip_prefix("mural-wp://wallpaper").unwrap();
        assert_eq!(decode_wallpaper_path(path), Some(PathBuf::from("dir/my file#1.html")));
        assert!(decode_wallpaper_path("/../etc/passwd").is_none());
    }
}
