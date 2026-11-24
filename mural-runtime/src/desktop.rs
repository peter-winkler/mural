//! Desktop window positioning for the wallpaper WebView.
//!
//! Wayland (wlr-layer-shell): positions the window on the Background layer,
//! anchored to all screen edges, with no keyboard focus.
//!
//! X11 fallback: sets the window as borderless and fullscreen, then uses
//! xprop to mark it as `_NET_WM_WINDOW_TYPE_DESKTOP` after realization.

use gtk::prelude::*;
use gtk_layer_shell::LayerShell;

/// Configure `window` as a desktop-background surface.
///
/// Attempts Wayland layer-shell first; falls back to X11 type hints.
pub fn setup_as_wallpaper(window: &gtk::Window, monitor_index: u32, output_xy: Option<(i32, i32)>) {
    if try_setup_layer_shell(window, monitor_index, output_xy) {
        log::info!("[desktop] Using Wayland layer-shell");
    } else {
        log::info!("[desktop] Falling back to X11 desktop type hints");
        setup_x11_fallback(window);
    }
}

// ── Wayland (layer-shell) ─────────────────────────────────────────────────────

fn try_setup_layer_shell(
    window: &gtk::Window,
    monitor_index: u32,
    output_xy: Option<(i32, i32)>,
) -> bool {
    use gtk_layer_shell::{Edge, KeyboardMode, Layer};

    if !gtk_layer_shell::is_supported() {
        return false;
    }

    window.init_layer_shell();
    window.set_layer(Layer::Background);

    // Pin the surface to the requested monitor. Without this the compositor
    // places the background layer on whichever output it likes (usually the
    // focused one), so the wallpaper can land on the wrong screen.
    let monitor = gtk::gdk::Display::default().and_then(|display| {
        output_xy
            .and_then(|(x, y)| {
                (0..display.n_monitors())
                    .filter_map(|i| display.monitor(i))
                    .find(|monitor| {
                        let geometry = monitor.geometry();
                        geometry.x() == x && geometry.y() == y
                    })
            })
            .or_else(|| display.monitor(monitor_index as i32))
    });
    if let Some(monitor) = monitor {
        window.set_monitor(&monitor);
        log::info!(
            "[desktop] pinned wallpaper to output {:?}, fallback index {monitor_index}",
            output_xy
        );
    } else {
        log::warn!("[desktop] requested output {:?} and monitor index {monitor_index} unavailable; using compositor default", output_xy);
    }

    // Stretch across the entire output.
    for edge in [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom] {
        window.set_anchor(edge, true);
    }

    // -1 = don't reserve any exclusive zone (wallpaper is below everything).
    window.set_exclusive_zone(-1);

    // Wallpaper should not receive keyboard input.
    window.set_keyboard_mode(KeyboardMode::None);

    true
}

// ── X11 fallback ──────────────────────────────────────────────────────────────

fn setup_x11_fallback(window: &gtk::Window) {
    window.set_decorated(false);
    window.maximize();

    // After the window is realized and has an X11 ID, set EWMH window type.
    window.connect_realize(|w| {
        set_x11_desktop_type(w);
    });
}

/// Use xprop to mark the X11 window as `_NET_WM_WINDOW_TYPE_DESKTOP` and
/// `_NET_WM_STATE_BELOW` so it sits behind all application windows.
fn set_x11_desktop_type(window: &gtk::Window) {
    let title = window.title().unwrap_or_default().to_string();

    // Brief delay to let the window be mapped before xprop can see it.
    glib::timeout_add_local(std::time::Duration::from_millis(200), move || {
        apply_xprop_hints(&title);
        glib::ControlFlow::Break
    });
}

fn apply_xprop_hints(window_title: &str) {
    let id_output = std::process::Command::new("xdotool")
        .args(["search", "--name", window_title])
        .output();

    let window_id = match id_output {
        Ok(out) if out.status.success() => String::from_utf8_lossy(&out.stdout).trim().to_string(),
        _ => {
            log::warn!("[desktop] xdotool not found; window may not be positioned as desktop");
            return;
        }
    };

    if window_id.is_empty() {
        return;
    }

    // _NET_WM_WINDOW_TYPE = DESKTOP
    let _ = std::process::Command::new("xprop")
        .args([
            "-id",
            &window_id,
            "-f",
            "_NET_WM_WINDOW_TYPE",
            "32a",
            "-set",
            "_NET_WM_WINDOW_TYPE",
            "_NET_WM_WINDOW_TYPE_DESKTOP",
        ])
        .status();

    // _NET_WM_STATE = BELOW
    let _ = std::process::Command::new("xprop")
        .args([
            "-id",
            &window_id,
            "-f",
            "_NET_WM_STATE",
            "32a",
            "-set",
            "_NET_WM_STATE",
            "_NET_WM_STATE_BELOW",
        ])
        .status();

    log::info!("[desktop] X11 EWMH hints applied to window {}", window_id);
}
