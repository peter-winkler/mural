# Mural

A live wallpaper manager for Linux using [linux-wallpaperengine](https://github.com/Almamu/linux-wallpaperengine). Built with Rust (Tauri) and React/TypeScript.

## ✨ Features

### Workshop Integration
- 🔍 **Browse & Search** - Search Steam Workshop with filters and tags
- 🖼️ **Rich Previews** - View high-quality preview images and details
- ⬇️ **One-Click Download** - Download wallpapers via SteamCMD
- ⭐ **Ratings & Stats** - View popularity, ratings, and download counts

### Wallpaper Management
- 🎨 **Apply Wallpapers** - Set downloaded wallpapers with one click
- ⏯️ **Control Playback** - Play, pause, stop wallpapers
- 📚 **Library Management** - Organize wallpapers with favorites and collections
- 🔄 **Playlist Rotation** - Auto-cycle through wallpapers
  - Sequential, Random, or Time-based rotation
  - Configurable intervals

### Performance & Configuration
- ⚙️ **Performance Controls** - Adjust FPS (15-60fps), quality presets
- 🔋 **Smart Auto-Pause** - Pause on low battery or fullscreen apps
- 🎵 **Audio Control** - Enable/disable audio and volume control
- 🖱️ **Mouse Input** - Toggle mouse interaction

### System Integration
- 🚀 **Auto-Start Service** - Systemd integration for auto-start on login
- 📟 **System Tray** - Quick access controls from tray icon
- 💾 **SQLite Database** - Local library with metadata and collections

## 📦 Install layout

`just install` builds both binaries and installs to `~/.local` by default (use
`just install /path` to override):

- `bin/mural`
- `lib/mural/mural-runtime`
- `lib/mural/webext/libmuralwebext.so`
- `share/applications/mural.desktop` and hicolor application icons

The runtime resolves its web extension from `MURAL_WEBEXT_DIR`, then these
installed paths, before falling back to its development build output. Remove
these files with `just uninstall /path`.

### Flatpak

`packaging/flatpak/com.mural.app.yml` targets GNOME 47, whose Platform provides
GTK3 WebKitGTK 4.1. Before an offline Flatpak build, run `just flatpak-sources`;
it requires `flatpak-cargo-generator` and `flatpak-node-generator` to vendor
Cargo and npm sources.

The Flatpak uses `flatpak-spawn --host` for host integrations. Host binaries
that cannot run directly in the sandbox are: `linux-wallpaperengine`, SteamCMD
(via `steamcmd-rs`), `systemctl`, `pgrep`, `xrandr`, `mpv`, `setsid`, `xdotool`,
`xprop`, `pactl`, `parec`, `ffmpeg`, `glslangValidator`, and `xdg-open`; `sh`
and `which` only work for sandbox-visible programs. `gsettings` can use the
runtime's schemas. The in-tree helper currently wraps the launch/control paths
for linux-wallpaperengine (`setsid`), `systemctl`, `pgrep`, `xrandr`, and `mpv`;
SteamCMD remains a `steamcmd-rs` integration and needs an upstream host-spawn
adapter before downloads work inside Flatpak.

## 📋 Requirements

### Essential
- **Linux** - Tested on Arch, Ubuntu, Fedora
- **[linux-wallpaperengine](https://github.com/Almamu/linux-wallpaperengine)** - The wallpaper engine itself
- **[SteamCMD](https://developer.valvesoftware.com/wiki/SteamCMD)** - For downloading workshop items
- **Steam Installation** (optional) - For existing Steam authentication

### Build Dependencies
- **Rust** 1.70+ - `curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh`
- **Node.js** 18+ - For frontend development
- **System Libraries**:
  ```bash
  # Debian/Ubuntu
  sudo apt install libwebkit2gtk-4.1-dev build-essential curl wget libssl-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev

  # Arch
  sudo pacman -S webkit2gtk base-devel curl wget openssl appmenu-gtk-module gtk3 libappindicator-gtk3 librsvg

  # Fedora
  sudo dnf install webkit2gtk4.1-devel openssl-devel curl wget libappindicator-gtk3-devel librsvg2-devel
  sudo dnf group install "C Development Tools and Libraries"
  ```

## 🔑 Steam API Key (Optional)

To enable **full search functionality**, you'll need a Steam Web API key:

1. **Get Your API Key**: Visit [https://steamcommunity.com/dev/apikey](https://steamcommunity.com/dev/apikey)
2. **Configure**: Go to Settings > Steam API Key and enter your key
3. **Or use .env file**: Copy `.env.example` to `.env` and add your key

**Without API Key**: The application will work but search is limited to a curated list of popular wallpapers. Browse and download functionality work normally.

**With API Key**: Full search capabilities with custom queries, tags, and filters.

## 🚀 Installation

### Quick Setup

1. **Install linux-wallpaperengine**:
   ```bash
   # AUR (Arch)
   yay -S linux-wallpaperengine

   # Or build from source
   git clone https://github.com/Almamu/linux-wallpaperengine.git
   cd linux-wallpaperengine
   mkdir build && cd build
   cmake ..
   make
   sudo make install
   ```

2. **Install SteamCMD**:
   ```bash
   # Create directory
   mkdir ~/steamcmd && cd ~/steamcmd

   # Download
   wget https://steamcdn-a.akamaihd.net/client/installer/steamcmd_linux.tar.gz
   tar -xvzf steamcmd_linux.tar.gz

   # Run once to update
   ./steamcmd.sh +quit
   ```

3. **Clone and Build Mural**:
   ```bash
   git clone https://github.com/YOUR_USERNAME/mural.git
   cd mural

   # Install dependencies
   npm install

   # Development
   npm run tauri dev

   # Production build
   npm run tauri build
   ```

4. **Install Built Binary**:
   ```bash
   # After building, binary is at:
   # src-tauri/target/release/mural

   sudo cp src-tauri/target/release/mural /usr/local/bin/
   ```

## 🎯 Usage

### First Launch

1. **Open Application**: Launch from terminal or application menu
2. **Check Status**: Application will detect linux-wallpaperengine and SteamCMD
3. **Browse Workshop**: Click "Browse" to explore popular wallpapers
4. **Download**: Click any wallpaper → "Download" → Wait for completion
5. **Apply**: Click "Apply Wallpaper" to set as active

### System Tray

- **Left Click**: Show/Hide window
- **Right Click**: Quick access menu
  - Pause/Resume Wallpaper
  - Next Wallpaper
  - Show Window
  - Quit

## 🔧 Configuration

### Performance Presets

**Low** (Low-end systems)
- FPS: 15
- Scale: 0.75x
- Audio: Optional

**Medium** (Default)
- FPS: 30
- Scale: 1.0x
- Audio: Enabled

**High** (High-end systems)
- FPS: 60
- Scale: 1.25x
- Audio: Enabled

### Auto-Start Service

Enable systemd service for auto-start on login:

1. Open Settings → System Service
2. Click "Install Service"
3. Click "Enable Service"
4. Wallpaper will start automatically on next login

### Pausing the wallpaper from scripts (render inhibit)

`scripts/mural-inhibit` (Python 3, standard library only) lets a host script
pause the native wallpaper renderer — for example during a GPU benchmark — and
reliably get it back. It talks to the running `mural-runtime` over its socket,
so it works outside the Flatpak sandbox without starting it.

```bash
token=$(scripts/mural-inhibit inhibit --reason "gpu benchmark" --ttl 900) || exit
trap 'scripts/mural-inhibit uninhibit "$token"' EXIT
run-benchmark
```

- `inhibit --reason R --ttl N` takes a lease and prints its token. Rendering
  stays paused while any lease is live; a lease ends when released or after
  `N` seconds (at most 86400), so a crashed script cannot leave the wallpaper
  frozen. Leases nest: several holders each take their own.
- `renew TOKEN --ttl N` restarts a lease's TTL; `uninhibit TOKEN` releases it.
- `status [--json]` shows each runtime's pause state, reasons and leases.
- Releasing leases never resumes a wallpaper paused by hand (the app or tray
  pause button), on battery, or behind a fullscreen window.

Sockets are found at `/run/user/$UID/app/com.mural.app/mural-runtime.sock`
(Flatpak) and `$XDG_RUNTIME_DIR/mural-*.sock`; every live one is used.
`--socket PATH` overrides this. Exit codes: `0` done, `2` usage error,
`3` Mural not running, `4` the runtime refused or the token is unknown.

While paused, the runtime stops its frame driver and the page's
`requestAnimationFrame` loop, and pauses playing `<video>`/`<audio>` elements
and running CSS animations, so the wallpaper draws no new frames. GPU memory
stays allocated (the WebGL context is kept for an instant resume). Not
covered: pages that draw from `setTimeout`/`setInterval`, animated GIFs, and
video wallpapers played by mpv (they do not go through `mural-runtime`).

### Wallpaper Engine renderer (wallpiper) prerequisites

Settings → "Wallpaper Engine renderer (wallpiper)" runs a read-only check of
what [wallpiper](https://github.com/ejalxndr/wallpiper) would need to run
the real Wallpaper Engine under Proton: its binaries, the desktop portal,
Steam root, Wallpaper Engine install, Proton build, prefix, GPU render node and
whether `wallpiperd` is running. Nothing is started or installed; the renderer
is not wired into Mural yet.

`wallpiperd`/`wallpiperctl` are looked up in `MURAL_WALLPIPER_DIR` (for example
a wallpiper checkout's `build/release`), then `PATH`, `~/.local/lib/wallpiper`,
`/usr/lib/wallpiper` and `/usr/local/lib/wallpiper`. wallpiper's own
`WALLPIPER_*` overrides (`WALLPIPER_PORTAL`, `WALLPIPER_STEAM_ROOT`,
`WALLPIPER_PROTON_BIN`, `WALLPIPER_WE_EXE`, `WALLPIPER_TEMP_DIR`) are honoured.

## 📁 Project Structure

```
mural/
├── src-tauri/              # Rust backend
│   ├── src/
│   │   ├── steam/          # Steam Workshop API & SteamCMD
│   │   │   ├── api.rs      # Workshop API client
│   │   │   ├── session.rs  # Download manager
│   │   │   └── auth.rs     # Steam auth detection
│   │   ├── wallpaper/      # Wallpaper management
│   │   │   ├── manager.rs  # Process control
│   │   │   ├── config.rs   # Settings
│   │   │   └── playlist.rs # Rotation engine
│   │   ├── library/        # Local database
│   │   │   ├── db.rs       # SQLite operations
│   │   │   └── models.rs   # Data models
│   │   ├── system/         # System integration
│   │   │   ├── service.rs  # Systemd
│   │   │   └── tray.rs     # System tray
│   │   └── lib.rs          # Tauri commands
│   └── Cargo.toml
├── src/                    # React frontend
│   ├── components/         # UI components
│   ├── App.tsx            # Main app
│   └── main.tsx           # Entry point
└── package.json
```

## 🛠️ Development

### Run in Development

```bash
npm run tauri dev
```

### Build for Production

```bash
npm run tauri build
```

### Run Tests

```bash
# Rust tests
cd src-tauri
cargo test
```

## 🐛 Troubleshooting

### "Search requires a Steam API key"

- **Issue**: Workshop search returns "Forbidden" error
- **Cause**: Steam's search API requires authentication
- **Solution**:
  1. Get API key from [https://steamcommunity.com/dev/apikey](https://steamcommunity.com/dev/apikey)
  2. Go to Settings > Steam API Key and enter it
- **Workaround**: Use "Popular" view which works without API key

### "linux-wallpaperengine not found"

- Install linux-wallpaperengine
- Ensure it's in PATH or at `/usr/bin/linux-wallpaperengine`
- Check installation: `which linux-wallpaperengine`

### "SteamCMD not available"

- Install SteamCMD (see Installation section)
- Ensure `steamcmd.sh` is accessible
- Check: `~/steamcmd/steamcmd.sh` exists

### "Failed to download wallpaper"

- Check SteamCMD installation
- Try manual download: `steamcmd +login anonymous +workshop_download_item 431960 WORKSHOP_ID +quit`
- Check internet connection

### Wallpaper not appearing

- Verify linux-wallpaperengine works: `linux-wallpaperengine /path/to/wallpaper`
- Check wallpaper files exist
- Review logs: `journalctl --user -u mural`

## 📄 License

MIT License

## 🙏 Acknowledgments

- [linux-wallpaperengine](https://github.com/Almamu/linux-wallpaperengine) - Core wallpaper engine
- [Tauri](https://tauri.app/) - Application framework
- Steam Workshop - Wallpaper content source

## 🤝 Contributing

Contributions welcome! Please:

1. Fork the repository
2. Create feature branch (`git checkout -b feature/amazing-feature`)
3. Commit changes (`git commit -m 'Add amazing feature'`)
4. Push to branch (`git push origin feature/amazing-feature`)
5. Open Pull Request

---

**Made with ❤️ for the Linux community**
