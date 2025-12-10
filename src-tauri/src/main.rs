// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // Load .env file from config directory (works regardless of working directory)
    if let Some(config_dir) = dirs::config_dir() {
        let env_path = config_dir.join("mural").join(".env");
        if env_path.exists() {
            dotenvy::from_path(&env_path).ok();
        }
    }

    // Also try current directory for development
    dotenvy::dotenv().ok();

    mural_lib::run()
}
