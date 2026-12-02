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
pub fn setup_as_wallpaper(
    window: &gtk::Window,
    monitor_index: u32,
    output: Option<&crate::outputs::OutputInfo>,
) {
    if try_setup_layer_shell(window, monitor_index, output) {
        log::info!("[desktop] Using Wayland layer-shell");
    } else {
        log::info!("[desktop] Falling back to X11 desktop type hints");
        setup_x11_fallback(window);
    }
}

// ── Wayland (layer-shell) ─────────────────────────────────────────────────────

/// A GDK monitor as far as output matching needs it.
#[derive(Debug, Clone, PartialEq)]
struct SeenMonitor {
    x: i32,
    y: i32,
    make: String,
    model: String,
}

/// Which GDK monitor is the requested output: the only one with its make and
/// model, else the one at its position (reliable outside Flatpak), else
/// `fallback_index`.
fn pick_monitor(
    monitors: &[SeenMonitor],
    output: Option<&crate::outputs::OutputInfo>,
    fallback_index: usize,
) -> Option<usize> {
    if let Some(o) = output {
        if !o.model.is_empty() {
            let same: Vec<usize> = monitors
                .iter()
                .enumerate()
                .filter(|(_, m)| m.make == o.make && m.model == o.model)
                .map(|(i, _)| i)
                .collect();
            if same.len() == 1 {
                return Some(same[0]);
            }
        }
        if let Some(i) = monitors.iter().position(|m| m.x == o.x && m.y == o.y) {
            return Some(i);
        }
    }
    (fallback_index < monitors.len()).then_some(fallback_index)
}

fn try_setup_layer_shell(
    window: &gtk::Window,
    monitor_index: u32,
    output: Option<&crate::outputs::OutputInfo>,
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
    let output_name = output.map(|o| o.name.as_str());
    let monitor = gtk::gdk::Display::default().and_then(|display| {
        let monitors: Vec<gtk::gdk::Monitor> =
            (0..display.n_monitors()).filter_map(|i| display.monitor(i)).collect();
        let seen: Vec<SeenMonitor> = monitors
            .iter()
            .map(|m| {
                let g = m.geometry();
                SeenMonitor {
                    x: g.x(),
                    y: g.y(),
                    make: m.manufacturer().map(|s| s.to_string()).unwrap_or_default(),
                    model: m.model().map(|s| s.to_string()).unwrap_or_default(),
                }
            })
            .collect();
        pick_monitor(&seen, output, monitor_index as usize).and_then(|i| monitors.get(i).cloned())
    });
    if let Some(monitor) = monitor {
        window.set_monitor(&monitor);
        log::info!(
            "[desktop] pinned wallpaper to {:?} ({:?} {:?}), fallback index {monitor_index}",
            output_name,
            monitor.manufacturer(),
            monitor.model()
        );
    } else {
        log::warn!("[desktop] requested output {output_name:?} and monitor index {monitor_index} unavailable; using compositor default");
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outputs::OutputInfo;

    fn mon(x: i32, y: i32, make: &str, model: &str) -> SeenMonitor {
        SeenMonitor { x, y, make: make.into(), model: model.into() }
    }

    fn out(x: i32, y: i32, make: &str, model: &str) -> OutputInfo {
        OutputInfo {
            name: "DP-1".into(),
            description: String::new(),
            x,
            y,
            width: 3440,
            height: 1440,
            scale: 1,
            make: make.into(),
            model: model.into(),
        }
    }

    #[test]
    fn flatpak_output_matches_by_model_when_positions_are_hidden() {
        // GDK sees the real layout; the sandbox's socket reported 0,0 for all.
        let gdk = [mon(0, 0, "Dell Inc.", "DELL P2725HE"), mon(1080, 400, "Microstep", "MPG343CQR")];
        assert_eq!(pick_monitor(&gdk, Some(&out(0, 0, "Microstep", "MPG343CQR")), 0), Some(1));
    }

    #[test]
    fn identical_monitors_fall_back_to_position() {
        let gdk = [mon(0, 0, "A", "B"), mon(1920, 0, "A", "B")];
        assert_eq!(pick_monitor(&gdk, Some(&out(1920, 0, "A", "B")), 0), Some(1));
        assert_eq!(pick_monitor(&gdk, None, 1), Some(1));
        assert_eq!(pick_monitor(&gdk, None, 5), None);
    }
}
