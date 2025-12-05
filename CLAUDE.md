# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Project Overview

Linux Wallpaper Engine Browser is a Tauri application (Rust + React/TypeScript) for browsing, downloading, and managing Steam Workshop wallpapers using [linux-wallpaperengine](https://github.com/Almamu/linux-wallpaperengine).

## Common Commands

```bash
# Development (loads .env for STEAM_API_KEY)
./run-dev.sh

# Development without API key (limited search)
npm run tauri dev

# Build production binary
npm run tauri build

# Rust tests
cd src-tauri && cargo test

# Build with HTTP bridge (for browser debugging)
cargo build --no-default-features --features http-bridge
```

## Architecture

### Backend (src-tauri/src/)

The Rust backend is organized into modules:

- **lib.rs** - Tauri command handlers and AppState initialization
- **steam/** - Steam Workshop integration
  - `api.rs` - Workshop API client (requires STEAM_API_KEY for full search)
  - `steamcmd.rs` - SteamCMD wrapper for downloading wallpapers
  - `auth.rs` - Steam installation detection
  - `credentials.rs` - Secure credential storage via system keyring
  - `progress.rs` - Download progress tracking
- **wallpaper/** - Wallpaper lifecycle management
  - `manager.rs` - Process control (start/stop/pause linux-wallpaperengine)
  - `config.rs` - Performance settings (FPS, quality, audio)
- **library/** - Local database (SQLite via sqlx)
  - `db.rs` - CRUD operations, collections, favorites
  - `models.rs` - Wallpaper, Collection, LibraryStats types
- **system/** - System integration
  - `service.rs` - Systemd service for auto-start
  - `tray.rs` - System tray icon and menu

### Frontend (src/)

React 19 with TypeScript, Tailwind CSS 4, and shadcn/ui-style components:

- **App.tsx** - Root component, view routing, wallpaper status polling
- **components/layout/** - AppShell, Sidebar, Header, NowPlayingBar, CommandPalette
- **components/workshop/** - WorkshopView, FilterBar, wallpaper grid with virtualization
- **components/library/** - LibraryView, CollectionTabs, LibraryToolbar
- **components/settings/** - SettingsView, SettingsSection
- **components/wallpaper/** - WallpaperCard, WallpaperGrid, WallpaperDetail modal
- **components/ui/** - Base components (Button, Dialog, Select, etc.)

### Tauri Command Flow

Frontend calls `invoke('command_name', { params })` which maps to `#[tauri::command]` functions in `lib.rs`. AppState holds shared instances:
- `WorkshopClient` - Steam API access
- `SteamCMD` - Download management with authenticated sessions
- `WallpaperManager` - linux-wallpaperengine process control
- `LibraryDatabase` - SQLite connection pool

## Key Patterns

### Steam API Key
The app works in two modes:
- **With API key**: Full search via Steam Web API (`STEAM_API_KEY` env var or `.env` file)
- **Without API key**: Limited to curated popular wallpapers

### SteamCMD Authentication
Downloads require Steam credentials stored in system keyring. Supports Steam Guard 2FA via shared_secret for automatic code generation.

### Wallpaper Detection
App auto-detects running linux-wallpaperengine processes by parsing `/proc/*/cmdline`, useful for tracking wallpapers started externally.

## External Dependencies

- **linux-wallpaperengine** - The actual wallpaper renderer (must be in PATH)
- **SteamCMD** - Steam command-line tool for downloading workshop content
- System libraries: webkit2gtk, libappindicator (for system tray)
