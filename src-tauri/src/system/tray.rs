use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Manager,
};

pub struct TrayManager;

impl TrayManager {
    pub fn setup_tray(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
        let play_pause = MenuItem::with_id(app, "play_pause", "Pause Wallpaper", true, None::<&str>)?;
        let next_wallpaper = MenuItem::with_id(app, "next", "Next Wallpaper", true, None::<&str>)?;
        let separator1 = MenuItem::with_id(app, "separator1", "---", false, None::<&str>)?;
        let show = MenuItem::with_id(app, "show", "Show Window", true, None::<&str>)?;
        let separator2 = MenuItem::with_id(app, "separator2", "---", false, None::<&str>)?;
        let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;

        let menu = Menu::with_items(
            app,
            &[&play_pause, &next_wallpaper, &separator1, &show, &separator2, &quit],
        )?;

        let _tray = TrayIconBuilder::new()
            .menu(&menu)
            .on_menu_event(Self::handle_menu_event)
            .on_tray_icon_event(Self::handle_tray_event)
            .build(app)?;

        log::info!("System tray initialized");

        Ok(())
    }

    fn handle_menu_event(app: &AppHandle, event: tauri::menu::MenuEvent) {
        match event.id.as_ref() {
            "quit" => {
                log::info!("Quit requested from tray");
                app.exit(0);
            }
            "show" => {
                log::info!("Show window requested from tray");
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.show();
                    let _ = window.set_focus();
                }
            }
            "play_pause" => {
                log::info!("Play/Pause toggled from tray");
                let _ = app.emit("tray:play_pause", ());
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
