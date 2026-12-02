//! Native fullscreen-occlusion detection via wlr-foreign-toplevel-management.
//!
//! Opens its own Wayland connection on a dedicated thread (separate from GTK's),
//! binds `zwlr_foreign_toplevel_manager_v1`, and watches every toplevel's state.
//! When a fullscreen, non-minimized toplevel covers this wallpaper's output it
//! signals [`PauseReason::Fullscreen`] so the runtime stops rendering; it clears
//! the reason when the fullscreen window goes away.
//!
//! Output matching: the runtime passes the logical (x, y) of the monitor this
//! instance renders on. Each output's logical position comes from `xdg-output`
//! (`wl_output.geometry` reports 0,0 on wlroots/Hyprland); a toplevel only
//! blocks us if it has entered the output at our position. If our output can't
//! be identified we fall back to pausing on any fullscreen toplevel so the
//! protection still applies.

use std::collections::{HashMap, HashSet};

use wayland_client::{
    protocol::{
        wl_output::{self, WlOutput},
        wl_registry::{self, WlRegistry},
    },
    Connection, Dispatch, Proxy, QueueHandle,
};
use wayland_protocols::xdg::xdg_output::zv1::client::{
    zxdg_output_manager_v1::ZxdgOutputManagerV1,
    zxdg_output_v1::{self, ZxdgOutputV1},
};
use wayland_protocols_wlr::foreign_toplevel::v1::client::{
    zwlr_foreign_toplevel_handle_v1::{self as ftl_handle, ZwlrForeignToplevelHandleV1},
    zwlr_foreign_toplevel_manager_v1::{self as ftl_mgr, ZwlrForeignToplevelManagerV1},
};

use crate::runtime::PauseReason;

// wlr-foreign-toplevel state enum values (from the protocol).
const STATE_MINIMIZED: u32 = 1;
const STATE_ACTIVATED: u32 = 2;
const STATE_FULLSCREEN: u32 = 3;

/// Handle that keeps the occlusion watcher thread alive. Dropping it signals the
/// thread to exit at its next dispatch.
pub struct OcclusionWatch {
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl Drop for OcclusionWatch {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Start watching for fullscreen occlusion on the output at `target_xy` (the
/// logical position of this instance's monitor; `None` falls back to any
/// output). Returns `None` if Wayland or the protocol is unavailable.
pub fn start(
    target_xy: Option<(i32, i32)>,
    pause_tx: glib::Sender<(PauseReason, bool)>,
) -> Option<OcclusionWatch> {
    let shared = if crate::outputs::inherited_wayland_socket() {
        crate::outputs::gdk_connection()
    } else {
        None
    };
    let conn = match shared.map(Ok).unwrap_or_else(crate::outputs::connect) {
        Ok(c) => c,
        Err(e) => {
            log::info!("[occlusion] no Wayland connection ({e}); fullscreen pause disabled");
            return None;
        }
    };
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop_thread = stop.clone();
    std::thread::Builder::new()
        .name("mural-occlusion".into())
        .spawn(move || run(conn, target_xy, pause_tx, stop_thread))
        .ok()?;
    Some(OcclusionWatch { stop })
}

fn run(
    conn: Connection,
    target_xy: Option<(i32, i32)>,
    pause_tx: glib::Sender<(PauseReason, bool)>,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
) {
    let mut queue = conn.new_event_queue();
    let qh = queue.handle();
    let _registry = conn.display().get_registry(&qh, ());

    let mut state = AppState {
        target_xy,
        pause_tx,
        qh: qh.clone(),
        manager_found: false,
        xdg_manager: None,
        wl_outputs: HashMap::new(),
        outputs: HashMap::new(),
        toplevels: HashMap::new(),
        last_blocked: false,
    };

    // Several roundtrips so the manager binds, outputs announce their logical
    // position, and existing toplevels report their initial state before we
    // block.
    for _ in 0..3 {
        if queue.roundtrip(&mut state).is_err() {
            return;
        }
    }
    if !state.manager_found {
        log::info!("[occlusion] compositor lacks wlr-foreign-toplevel; fullscreen pause disabled");
        return;
    }
    log::info!("[occlusion] watching for fullscreen windows (target output xy={:?})", target_xy);
    for o in state.outputs.values() {
        log::debug!("[occlusion]   output name={:?} xy=({},{})", o.name, o.x, o.y);
    }

    while !stop.load(std::sync::atomic::Ordering::Relaxed) {
        if queue.blocking_dispatch(&mut state).is_err() {
            break;
        }
    }
}

#[derive(Default)]
struct OutInfo {
    x: i32,
    y: i32,
    name: String,
}

#[derive(Default)]
struct TopInfo {
    fullscreen: bool,
    minimized: bool,
    activated: bool,
    outputs: HashSet<u32>,
}

struct AppState {
    target_xy: Option<(i32, i32)>,
    pause_tx: glib::Sender<(PauseReason, bool)>,
    qh: QueueHandle<Self>,
    manager_found: bool,
    xdg_manager: Option<ZxdgOutputManagerV1>,
    wl_outputs: HashMap<u32, WlOutput>,
    outputs: HashMap<u32, OutInfo>,
    toplevels: HashMap<u32, TopInfo>,
    last_blocked: bool,
}

impl AppState {
    /// Object ids of outputs whose logical position matches our target.
    fn our_outputs(&self) -> HashSet<u32> {
        match self.target_xy {
            Some((tx, ty)) => self
                .outputs
                .iter()
                .filter(|(_, o)| o.x == tx && o.y == ty)
                .map(|(id, _)| *id)
                .collect(),
            None => HashSet::new(),
        }
    }

    /// Recompute whether a fullscreen toplevel occludes our output and notify
    /// the runtime when the verdict changes.
    fn recompute(&mut self) {
        let ours = self.our_outputs();
        let blocked = self.toplevels.values().any(|t| {
            t.fullscreen
                && t.activated // only the focused fullscreen window occludes us
                && !t.minimized
                // No identified output → fall back to "any fullscreen blocks".
                && (ours.is_empty() || t.outputs.iter().any(|o| ours.contains(o)))
        });
        if blocked != self.last_blocked {
            self.last_blocked = blocked;
            log::info!(
                "[occlusion] fullscreen occlusion {}",
                if blocked { "started → pause" } else { "ended → resume" }
            );
            let _ = self.pause_tx.send((PauseReason::Fullscreen, blocked));
        }
    }

    /// Create an xdg_output for `output` if the manager is bound, so we learn its
    /// reliable logical position.
    fn ensure_xdg_output(&self, wl_id: u32, output: &WlOutput) {
        if let Some(mgr) = &self.xdg_manager {
            mgr.get_xdg_output(output, &self.qh, wl_id);
        }
    }
}

impl Dispatch<WlRegistry, ()> for AppState {
    fn event(
        state: &mut Self,
        registry: &WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let wl_registry::Event::Global { name, interface, version } = event else {
            return;
        };
        if interface == ZwlrForeignToplevelManagerV1::interface().name {
            registry.bind::<ZwlrForeignToplevelManagerV1, _, _>(name, version.min(3), qh, ());
            state.manager_found = true;
        } else if interface == ZxdgOutputManagerV1::interface().name {
            let mgr = registry.bind::<ZxdgOutputManagerV1, _, _>(name, version.min(3), qh, ());
            // Create xdg_outputs for any outputs already bound.
            let known: Vec<(u32, WlOutput)> =
                state.wl_outputs.iter().map(|(id, o)| (*id, o.clone())).collect();
            state.xdg_manager = Some(mgr);
            for (id, o) in known {
                state.ensure_xdg_output(id, &o);
            }
        } else if interface == WlOutput::interface().name {
            let output = registry.bind::<WlOutput, _, _>(name, version.min(4), qh, ());
            let id = output.id().protocol_id();
            state.ensure_xdg_output(id, &output);
            state.wl_outputs.insert(id, output);
            state.outputs.entry(id).or_default();
        }
    }
}

// wl_output events: only used as a fallback name source — its geometry position
// is unreliable on wlroots, so logical position comes from xdg-output below.
impl Dispatch<WlOutput, ()> for AppState {
    fn event(
        state: &mut Self,
        output: &WlOutput,
        event: wl_output::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Name { name } = event {
            let e = state.outputs.entry(output.id().protocol_id()).or_default();
            if e.name.is_empty() {
                e.name = name;
            }
        }
    }
}

impl Dispatch<ZxdgOutputManagerV1, ()> for AppState {
    fn event(
        _: &mut Self,
        _: &ZxdgOutputManagerV1,
        _: <ZxdgOutputManagerV1 as Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        // The manager is a pure factory — no events.
    }
}

// xdg_output carries the authoritative logical position. Its user data is the
// originating wl_output's protocol id.
impl Dispatch<ZxdgOutputV1, u32> for AppState {
    fn event(
        state: &mut Self,
        _: &ZxdgOutputV1,
        event: zxdg_output_v1::Event,
        wl_id: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zxdg_output_v1::Event::LogicalPosition { x, y } => {
                let e = state.outputs.entry(*wl_id).or_default();
                e.x = x;
                e.y = y;
                state.recompute();
            }
            zxdg_output_v1::Event::Name { name } => {
                state.outputs.entry(*wl_id).or_default().name = name;
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwlrForeignToplevelManagerV1, ()> for AppState {
    fn event(
        state: &mut Self,
        _: &ZwlrForeignToplevelManagerV1,
        event: ftl_mgr::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ftl_mgr::Event::Toplevel { toplevel } = event {
            state.toplevels.insert(toplevel.id().protocol_id(), TopInfo::default());
        }
    }

    // The `toplevel` event creates a new ZwlrForeignToplevelHandleV1 child.
    wayland_client::event_created_child!(AppState, ZwlrForeignToplevelManagerV1, [
        ftl_mgr::EVT_TOPLEVEL_OPCODE => (ZwlrForeignToplevelHandleV1, ()),
    ]);
}

impl Dispatch<ZwlrForeignToplevelHandleV1, ()> for AppState {
    fn event(
        state: &mut Self,
        handle: &ZwlrForeignToplevelHandleV1,
        event: ftl_handle::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let id = handle.id().protocol_id();
        match event {
            ftl_handle::Event::State { state: states } => {
                let mut fullscreen = false;
                let mut minimized = false;
                let mut activated = false;
                for chunk in states.chunks_exact(4) {
                    match u32::from_ne_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]) {
                        STATE_FULLSCREEN => fullscreen = true,
                        STATE_MINIMIZED => minimized = true,
                        STATE_ACTIVATED => activated = true,
                        _ => {}
                    }
                }
                if let Some(t) = state.toplevels.get_mut(&id) {
                    t.fullscreen = fullscreen;
                    t.minimized = minimized;
                    t.activated = activated;
                }
            }
            ftl_handle::Event::OutputEnter { output } => {
                if let Some(t) = state.toplevels.get_mut(&id) {
                    t.outputs.insert(output.id().protocol_id());
                }
            }
            ftl_handle::Event::OutputLeave { output } => {
                if let Some(t) = state.toplevels.get_mut(&id) {
                    t.outputs.remove(&output.id().protocol_id());
                }
            }
            ftl_handle::Event::Done => {
                state.recompute();
            }
            ftl_handle::Event::Closed => {
                state.toplevels.remove(&id);
                state.recompute();
            }
            _ => {}
        }
    }
}
