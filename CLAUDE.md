# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Project Overview

Mural is a Tauri application (Rust + React/TypeScript) for browsing, downloading, and managing Steam Workshop wallpapers using [linux-wallpaperengine](https://github.com/Almamu/linux-wallpaperengine).

## Common Commands

```bash
# Development (loads .env for STEAM_API_KEY)
./run-dev.sh

# Development without API key (limited search)
npm run tauri dev

# Build production binary
npm run tauri build

# TypeScript type checking
npx tsc --noEmit

# Rust tests
cd src-tauri && cargo test

# Build with HTTP bridge (for browser debugging)
cargo build --no-default-features --features http-bridge
```

## Architecture

### Backend (src-tauri/src/)

The Rust backend is organized into modules:

- **lib.rs** - All 50+ Tauri command handlers and AppState initialization
- **steam/** - Steam Workshop integration
  - `api.rs` - Workshop API client (requires STEAM_API_KEY for full search)
  - `session.rs` - SteamCMD wrapper for downloading wallpapers
  - `auth.rs` - Steam installation detection
- **wallpaper/** - Wallpaper lifecycle management
  - `manager.rs` - Process control (start/stop/pause linux-wallpaperengine)
  - `config.rs` - Performance settings (FPS, quality, audio); persisted to `~/.config/mural/settings.json`
  - `playlist.rs` - Rotation engine for cycling wallpapers
- **library/** - Local database (SQLite via sqlx)
  - `db.rs` - CRUD operations, collections, favorites
  - `models.rs` - Wallpaper, Collection, LibraryStats types
- **system/** - System integration
  - `service.rs` - Systemd service for auto-start
  - `tray.rs` - System tray icon and menu

### Frontend (src/)

React 19 with TypeScript, Tailwind CSS 4, and Radix UI primitives:

- **App.tsx** - Root component, view routing, polling loops for wallpaper/auth state
- **components/layout/** - AppShell, Sidebar, Header, NowPlayingBar, CommandPalette
- **components/workshop/** - WorkshopView, FilterBar, wallpaper grid with virtualization
- **components/library/** - LibraryView, CollectionTabs, LibraryToolbar
- **components/settings/** - SettingsView, SettingsSection
- **components/wallpaper/** - WallpaperCard, WallpaperGrid, WallpaperDetail modal
- **components/ui/** - Base components (Button, Dialog, Select, etc.)
- **hooks/** - `useGtkTheme` (GTK color extraction), `useInfiniteScroll`, `useSidebar`
- **types/tauri.ts** - All TypeScript types + wrapper functions for every Tauri command
- **lib/bridge.ts** - `apiCall()` helper routing to `invoke()` in Tauri or HTTP in browser

Import alias `@/*` maps to `./src/*`.

### Tauri Command Flow

Frontend calls typed wrapper functions in `types/tauri.ts`, which use `apiCall()` from `lib/bridge.ts`. This routes to `invoke('command_name', params)` in Tauri or to `http://127.0.0.1:3030/api` in browser dev mode (when `http-bridge` feature is enabled). Command handlers live in `lib.rs` and receive shared state via `AppState`:

- `WorkshopClient` - Steam API access
- `SteamSession` - Download management with authenticated sessions
- `WallpaperManager` - linux-wallpaperengine process control
- `LibraryDatabase` - SQLite connection pool

## Key Patterns

### State Management
There is no Redux/Zustand. App.tsx uses simple React hooks with two polling intervals:
- **2-second poll**: `is_wallpaper_running` + `get_current_wallpaper` for now-playing bar
- **5-second poll**: `get_steam_auth_status` for connection state

All views are mounted simultaneously with `display: none` (not unmounted) to preserve scroll position and filter state when switching views.

### Wallpaper Process Detachment
Wallpapers are launched via `setsid sh -c "linux-wallpaperengine ..."` so the process fully detaches and survives app closure. The manager tracks two PIDs: `current_pid` (app-spawned) and `detected_pid` (externally launched, discovered via `pgrep`). Pause/resume uses SIGSTOP/SIGCONT; stop uses SIGTERM then SIGKILL.

Two modes exist at runtime: **direct spawning** (default) and **systemd service** (if installed). The app detects which mode is active.

### Steam API Key
The app works in two modes:
- **With API key**: Full search via Steam Web API (Settings > Steam API Key or `STEAM_API_KEY` env var)
- **Without API key**: Limited to curated popular wallpapers

### SteamCMD Authentication
Downloads require Steam credentials stored in system keyring. Supports Steam Guard 2FA via shared_secret for automatic code generation.

### GTK Theme Integration
`useGtkTheme` fetches colors from the backend (`get_theme_colors` calls GTK APIs) and applies them as CSS custom properties (`--color-*`), allowing the UI to adapt to the system theme automatically.

### Logging
The backend uses an in-memory buffered logger queryable via `get_logs`, `get_logs_since`, and `clear_logs` commands. A "Dev Logs" view in the frontend polls and displays these logs—useful for debugging without a terminal.

### Wallpaper Detection
App auto-detects running linux-wallpaperengine processes by parsing `/proc/*/cmdline` via `pgrep`, filtering for `--screen-root` desktop wallpapers (not bash wrappers).

## External Dependencies

- **linux-wallpaperengine** - The actual wallpaper renderer (must be in PATH)
- **SteamCMD** - Steam command-line tool for downloading workshop content
- **xrandr** - Monitor detection (parsed by `get_available_monitors`)
- System libraries: webkit2gtk, libappindicator (for system tray)
