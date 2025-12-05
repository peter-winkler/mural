// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // Load .env file if it exists
    dotenvy::dotenv().ok();

    wallpaper_engine_browser_lib::run()
}
