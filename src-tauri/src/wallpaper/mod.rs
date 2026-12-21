pub mod config;
pub mod manager;
pub mod manifest;
pub mod mpv;
pub mod native_runtime;
pub mod pkg;
pub mod process;
pub mod scene_harness;
pub mod shader_harness;
pub mod tex;
pub mod wallpiper;
pub mod we;

pub use config::{MonitorInfo, WallpaperConfig};
pub use manager::{detect_wallpaper_kind, WallpaperKind, WallpaperManager, WallpaperWarning};
pub use manifest::{is_mural_wallpaper, MuralManifest};
