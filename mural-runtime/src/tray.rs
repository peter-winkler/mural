//! The Mural tray icon, owned by the runtime so it is shown for exactly as
//! long as a wallpaper is: the UI app may be closed, or never started when the
//! autostart service brought the wallpaper up at login.
//!
//! A StatusNotifierItem over D-Bus (ksni), which needs no appindicator
//! library. Menu actions reach the GTK main thread over the runtime's existing
//! channels; nothing here touches GTK.

use crate::ipc::IpcRequest;
use crate::runtime::PauseReason;
use ksni::blocking::{Handle, TrayMethods};
use ksni::menu::{CheckmarkItem, MenuItem, StandardItem};

pub struct MuralTray {
    title: String,
    paused: bool,
    icon_name: String,
    icons: Vec<ksni::Icon>,
    pause_tx: glib::Sender<(PauseReason, bool)>,
    ipc_tx: glib::Sender<IpcRequest>,
}

impl ksni::Tray for MuralTray {
    fn id(&self) -> String {
        "mural".into()
    }

    fn title(&self) -> String {
        "Mural".into()
    }

    fn icon_name(&self) -> String {
        self.icon_name.clone()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        self.icons.clone()
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: "Mural".into(),
            description: status_line(&self.title, self.paused),
            ..Default::default()
        }
    }

    /// Left click opens the app, as the UI's own tray icon did.
    fn activate(&mut self, _x: i32, _y: i32) {
        open_mural_app();
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        vec![
            StandardItem {
                label: status_line(&self.title, self.paused),
                enabled: false,
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            CheckmarkItem {
                label: "Paused".into(),
                checked: self.paused,
                activate: Box::new(|t: &mut Self| {
                    t.paused = !t.paused;
                    let _ = t.pause_tx.send((PauseReason::Manual, t.paused));
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Open Mural".into(),
                activate: Box::new(|_: &mut Self| open_mural_app()),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Stop Wallpaper".into(),
                icon_name: "process-stop".into(),
                activate: Box::new(|t: &mut Self| {
                    let _ = t.ipc_tx.send(IpcRequest::Stop);
                }),
                ..Default::default()
            }
            .into(),
        ]
    }
}

fn status_line(title: &str, paused: bool) -> String {
    if paused {
        format!("{title} (paused)")
    } else {
        title.to_owned()
    }
}

/// Show the tray icon. `None` when no StatusNotifier host is reachable; the
/// wallpaper runs on without one.
pub fn start(
    title: String,
    pause_tx: glib::Sender<(PauseReason, bool)>,
    ipc_tx: glib::Sender<IpcRequest>,
) -> Option<Handle<MuralTray>> {
    let flatpak = in_flatpak();
    let tray = MuralTray {
        title,
        paused: false,
        icon_name: std::env::var("FLATPAK_ID").unwrap_or_else(|_| "mural".into()),
        icons: load_icons(),
        pause_tx,
        ipc_tx,
    };
    // Flatpak does not let the app own org.kde.StatusNotifierItem-* names;
    // hosts accept an item registered by its unique bus name instead.
    match tray.disable_dbus_name(flatpak).spawn() {
        Ok(handle) => {
            log::info!("[tray] icon shown");
            Some(handle)
        }
        Err(e) => {
            log::info!("[tray] no tray icon ({e})");
            None
        }
    }
}

/// Keep the menu's Paused check in step with pauses from elsewhere
/// (SIGUSR1/SIGUSR2 from the app).
pub fn set_paused(handle: &Handle<MuralTray>, paused: bool) {
    handle.update(|t| t.paused = paused);
}

fn in_flatpak() -> bool {
    std::path::Path::new("/.flatpak-info").exists()
}

/// Start the Mural app, or raise it: its single-instance guard hands a second
/// launch to the running one. Under Flatpak it is launched on the host as its
/// own sandbox, not inside this one, which ends when the wallpaper stops.
fn open_mural_app() {
    let mut cmd = if in_flatpak() {
        let app_id = std::env::var("FLATPAK_ID").unwrap_or_else(|_| "com.mural.app".into());
        let mut c = std::process::Command::new("flatpak-spawn");
        c.args(["--host", "flatpak", "run", &app_id]);
        c
    } else {
        let sibling = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|dir| dir.join("mural")))
            .filter(|p| p.is_file());
        std::process::Command::new(sibling.unwrap_or_else(|| "mural".into()))
    };
    use std::os::unix::process::CommandExt;
    cmd.process_group(0)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    match cmd.spawn() {
        Ok(mut child) => {
            std::thread::spawn(move || child.wait());
        }
        Err(e) => log::warn!("[tray] could not start Mural: {e}"),
    }
}

/// The app icon as ARGB32 pixmaps, so the icon shows even where the host
/// cannot resolve the icon name.
fn load_icons() -> Vec<ksni::Icon> {
    [
        &include_bytes!("../../src-tauri/icons/32x32.png")[..],
        &include_bytes!("../../src-tauri/icons/128x128.png")[..],
    ]
    .iter()
    .filter_map(|png| decode_png(png))
    .collect()
}

fn decode_png(bytes: &[u8]) -> Option<ksni::Icon> {
    use gtk::gdk_pixbuf::prelude::*;
    let loader = gtk::gdk_pixbuf::PixbufLoader::new();
    loader.write(bytes).ok()?;
    loader.close().ok()?;
    let pixbuf = loader.pixbuf()?;
    let (w, h) = (pixbuf.width(), pixbuf.height());
    let channels = pixbuf.n_channels() as usize;
    let stride = pixbuf.rowstride() as usize;
    let pixels = pixbuf.read_pixel_bytes();
    Some(ksni::Icon { width: w, height: h, data: rgba_to_argb(&pixels, w as usize, h as usize, stride, channels) })
}

/// GdkPixbuf rows (RGB or RGBA, padded to `stride`) to SNI's ARGB32 in
/// network byte order.
fn rgba_to_argb(pixels: &[u8], w: usize, h: usize, stride: usize, channels: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for x in 0..w {
            let p = &pixels[y * stride + x * channels..];
            let a = if channels == 4 { p[3] } else { 255 };
            out.extend_from_slice(&[a, p[0], p[1], p[2]]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixbuf_rows_become_argb() {
        // 2x1 RGBA with a padded row: red opaque, green half-transparent.
        let px = [255, 0, 0, 255, 0, 255, 0, 128, 9, 9];
        assert_eq!(rgba_to_argb(&px, 2, 1, 10, 4), vec![255, 255, 0, 0, 128, 0, 255, 0]);
        // RGB without alpha is opaque.
        assert_eq!(rgba_to_argb(&[1, 2, 3], 1, 1, 3, 3), vec![255, 1, 2, 3]);
    }

    #[test]
    fn status_marks_a_paused_wallpaper() {
        assert_eq!(status_line("The Original", false), "The Original");
        assert_eq!(status_line("The Original", true), "The Original (paused)");
    }
}
