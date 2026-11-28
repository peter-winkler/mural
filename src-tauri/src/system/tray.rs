use crate::AppState;
use tauri::{
    image::Image,
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Manager,
};

const TRAY_ID: &str = "mural-tray";

pub struct TrayManager;

impl TrayManager {
    pub fn setup_tray(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
        let menu = Self::build_menu(app, false)?;

        let mut builder = TrayIconBuilder::with_id(TRAY_ID).menu(&menu);
        if let Ok(icon) = Image::from_bytes(include_bytes!("../../icons/32x32.png")) {
            builder = builder.icon(icon);
        } else if let Some(icon) = app.default_window_icon() {
            builder = builder.icon(icon.clone());
        }
        let _tray = builder
            .on_menu_event(Self::handle_menu_event)
            .on_tray_icon_event(Self::handle_tray_event)
            .build(app)?;

        log::info!("System tray initialized");

        Ok(())
    }

    fn build_menu(app: &AppHandle, paused: bool) -> tauri::Result<Menu<tauri::Wry>> {
        let pp_label = if paused {
            "Resume Wallpaper"
        } else {
            "Pause Wallpaper"
        };
        let play_pause = MenuItem::with_id(app, "play_pause", pp_label, true, None::<&str>)?;
        let next_wallpaper = MenuItem::with_id(app, "next", "Next Wallpaper", true, None::<&str>)?;
        let show = MenuItem::with_id(app, "show", "Show Window", true, None::<&str>)?;
        let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
        Menu::with_items(app, &[&play_pause, &next_wallpaper, &show, &quit])
    }

    fn handle_menu_event(app: &AppHandle, event: tauri::menu::MenuEvent) {
        match event.id.as_ref() {
            "quit" => {
                log::info!("Quit requested from tray");
                if let Some(state) = app.try_state::<AppState>() {
                    let steam_session = state.steam_session.clone();
                    if steam_session.is_podman() {
                        std::process::exit(0);
                    }
                    tauri::async_runtime::spawn(async move {
                        steam_session.close().await;
                        std::process::exit(0);
                    });
                } else {
                    app.exit(0);
                }
            }
            "show" => {
                log::info!("Show window requested from tray");
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.show();
                    let _ = window.set_focus();
                }
            }
            "play_pause" => {
                if let Some(state) = app.try_state::<AppState>() {
                    let paused = state.wallpaper_manager.is_paused();
                    let result = if paused {
                        state.wallpaper_manager.resume_wallpaper()
                    } else {
                        state.wallpaper_manager.pause_wallpaper()
                    };
                    if let Err(e) = result {
                        log::error!("[tray] play_pause failed: {}", e);
                        return;
                    }
                    // Rebuild the menu with the updated label and swap it out.
                    let app = app.clone();
                    std::thread::spawn(move || {
                        if let Some(tray) = app.tray_by_id(TRAY_ID) {
                            let new_paused = !paused;
                            if let Ok(menu) = Self::build_menu(&app, new_paused) {
                                let _ = tray.set_menu(Some(menu));
                            }
                        }
                    });
                }
            }
            "next" => {
                log::info!("Next wallpaper requested from tray");
                let _ = app.emit("tray:next_wallpaper", ());
            }
            _ => {}
        }
    }

    fn handle_tray_event(tray: &tauri::tray::TrayIcon, event: TrayIconEvent) {
        if let TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        } = event
        {
            let app = tray.app_handle();
            if let Some(window) = app.get_webview_window("main") {
                if window.is_visible().unwrap_or(false) {
                    let _ = window.hide();
                } else {
                    let _ = window.show();
                    let _ = window.set_focus();
                }
            }
        }
    }
}
