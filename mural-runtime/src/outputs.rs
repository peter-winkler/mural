//! Wayland output discovery shared by `--list-outputs` and monitor selection.

use anyhow::{Context, Result};
use serde::Serialize;
use std::collections::HashMap;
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

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct OutputInfo {
    pub name: String,
    pub description: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub scale: i32,
    /// wl_output make and model: how GDK names the monitor too. Positions
    /// cannot identify it under Flatpak, whose restricted Wayland socket
    /// reports every output at 0,0 while GDK sees the real layout.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub make: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub model: String,
}

#[derive(Default)]
struct State {
    manager: Option<ZxdgOutputManagerV1>,
    qh: Option<QueueHandle<Self>>,
    outputs: HashMap<u32, OutputInfo>,
    wl_outputs: HashMap<u32, WlOutput>,
}

impl State {
    fn ensure_xdg(&self, id: u32, output: &WlOutput) {
        if let (Some(manager), Some(qh)) = (&self.manager, &self.qh) {
            manager.get_xdg_output(output, qh, id);
        }
    }
}

/// A helper connection to the compositor that leaves `WAYLAND_SOCKET` alone.
///
/// An inherited `WAYLAND_SOCKET` can be used once, and it is reserved for
/// GTK: under Flatpak it is the one connection without a security context,
/// the only one on which the compositor offers wlr-layer-shell. Taking it here
/// for output discovery made the wallpaper an ordinary window. Helpers use the
/// `WAYLAND_DISPLAY` socket instead.
pub fn connect() -> Result<Connection> {
    if !inherited_wayland_socket() {
        return Connection::connect_to_env().context("failed to connect to Wayland");
    }
    let path = display_socket_path().context("WAYLAND_DISPLAY socket path unknown")?;
    let stream = std::os::unix::net::UnixStream::connect(&path)
        .with_context(|| format!("failed to connect to {}", path.display()))?;
    Connection::from_socket(stream).context("failed to connect to Wayland")
}

static INHERITED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

/// Whether the runtime was started with an inherited `WAYLAND_SOCKET`.
/// libwayland unsets the variable once GTK connects, so `main` asks first.
pub fn inherited_wayland_socket() -> bool {
    *INHERITED.get_or_init(|| std::env::var_os("WAYLAND_SOCKET").is_some())
}

/// A connection sharing GDK's own `wl_display`, with its own event queue.
/// Under Flatpak that is the only connection on which privileged protocols
/// (wlr-foreign-toplevel for the fullscreen pause) are offered. Main thread,
/// after GTK init.
pub fn gdk_connection() -> Option<Connection> {
    use gtk::glib::translate::ToGlibPtr;
    extern "C" {
        fn gdk_wayland_display_get_wl_display(
            display: *mut gtk::gdk::ffi::GdkDisplay,
        ) -> *mut std::ffi::c_void;
    }
    let display = gtk::gdk::Display::default()?;
    if !gtk::glib::prelude::ObjectExt::type_(&display).name().contains("Wayland") {
        return None;
    }
    let raw: *mut gtk::gdk::ffi::GdkDisplay = display.to_glib_none().0;
    // SAFETY: a GdkWaylandDisplay, which lives as long as the process; the
    // foreign backend never closes it.
    let wl = unsafe { gdk_wayland_display_get_wl_display(raw) };
    if wl.is_null() {
        return None;
    }
    let backend = unsafe { wayland_client::backend::Backend::from_foreign_display(wl.cast()) };
    Some(Connection::from_backend(backend))
}

fn display_socket_path() -> Option<std::path::PathBuf> {
    let display = std::env::var_os("WAYLAND_DISPLAY").unwrap_or_else(|| "wayland-0".into());
    let display = std::path::PathBuf::from(display);
    if display.is_absolute() {
        return Some(display);
    }
    Some(std::path::PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join(display))
}

/// Enumerate compositor outputs without initializing GTK or creating a window.
pub fn list() -> Result<Vec<OutputInfo>> {
    let conn = connect()?;
    let mut queue = conn.new_event_queue();
    let qh = queue.handle();
    conn.display().get_registry(&qh, ());
    let mut state = State {
        qh: Some(qh),
        ..Default::default()
    };
    // The first roundtrip discovers globals; subsequent ones deliver xdg-output
    // name and logical geometry events.
    for _ in 0..3 {
        queue
            .roundtrip(&mut state)
            .context("Wayland output roundtrip failed")?;
    }
    let mut outputs: Vec<_> = state
        .outputs
        .into_values()
        .filter(|o| !o.name.is_empty())
        .collect();
    outputs.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(outputs)
}

impl Dispatch<WlRegistry, ()> for State {
    fn event(
        state: &mut Self,
        registry: &WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        else {
            return;
        };
        if interface == ZxdgOutputManagerV1::interface().name {
            state.manager =
                Some(registry.bind::<ZxdgOutputManagerV1, _, _>(name, version.min(3), qh, ()));
            for (id, output) in &state.wl_outputs {
                state.ensure_xdg(*id, output);
            }
        } else if interface == WlOutput::interface().name {
            let output = registry.bind::<WlOutput, _, _>(name, version.min(4), qh, ());
            let id = output.id().protocol_id();
            state.outputs.insert(
                id,
                OutputInfo {
                    name: String::new(),
                    description: String::new(),
                    x: 0,
                    y: 0,
                    width: 0,
                    height: 0,
                    scale: 1,
                    make: String::new(),
                    model: String::new(),
                },
            );
            state.ensure_xdg(id, &output);
            state.wl_outputs.insert(id, output);
        }
    }
}
impl Dispatch<WlOutput, ()> for State {
    fn event(
        state: &mut Self,
        output: &WlOutput,
        event: wl_output::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(info) = state.outputs.get_mut(&output.id().protocol_id()) else {
            return;
        };
        match event {
            wl_output::Event::Name { name } if info.name.is_empty() => info.name = name,
            wl_output::Event::Description { description } => info.description = description,
            wl_output::Event::Mode { width, height, .. } => {
                info.width = width;
                info.height = height;
            }
            wl_output::Event::Scale { factor } => info.scale = factor,
            wl_output::Event::Geometry { make, model, .. } => {
                info.make = make;
                info.model = model;
            }
            _ => {}
        }
    }
}
impl Dispatch<ZxdgOutputManagerV1, ()> for State {
    fn event(
        _: &mut Self,
        _: &ZxdgOutputManagerV1,
        _: <ZxdgOutputManagerV1 as Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
impl Dispatch<ZxdgOutputV1, u32> for State {
    fn event(
        state: &mut Self,
        _: &ZxdgOutputV1,
        event: zxdg_output_v1::Event,
        id: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(info) = state.outputs.get_mut(id) else {
            return;
        };
        match event {
            zxdg_output_v1::Event::LogicalPosition { x, y } => {
                info.x = x;
                info.y = y;
            }
            zxdg_output_v1::Event::LogicalSize { width, height } => {
                info.width = width;
                info.height = height;
            }
            zxdg_output_v1::Event::Name { name } => info.name = name,
            zxdg_output_v1::Event::Description { description } => info.description = description,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn output_name_selection_is_exact() {
        let outputs = vec![OutputInfo {
            name: "DP-1".into(),
            description: String::new(),
            x: 0,
            y: 0,
            width: 1,
            height: 1,
            scale: 1,
            make: String::new(),
            model: String::new(),
        }];
        assert_eq!(
            outputs
                .iter()
                .find(|o| o.name == "DP-1")
                .map(|o| (o.x, o.y)),
            Some((0, 0))
        );
        assert!(outputs.iter().all(|o| o.name != "DP-10"));
    }
}
