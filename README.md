# Wallpaper Engine Browser for Linux

A comprehensive Linux application for browsing, downloading, and managing Steam Workshop wallpapers for [linux-wallpaperengine](https://github.com/Almamu/linux-wallpaperengine). Built with Rust (Tauri) and React/TypeScript.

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
2. **Configure**: Copy `.env.example` to `.env` and add your key
3. **Launch**: Use `./run-dev.sh` to run with API key support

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

3. **Clone and Build Wallpaper Engine Browser**:
   ```bash
   git clone <repository-url>
   cd linux-wallpaperengine-browser

   # Install dependencies
   npm install

   # Configure Steam API key (optional but recommended)
   cp .env.example .env
   # Edit .env and add your Steam Web API key
   # Get one from: https://steamcommunity.com/dev/apikey

   # Development (with API key)
   ./run-dev.sh

   # Or without API key (limited to popular wallpapers)
   npm run tauri dev

   # Production build
   npm run tauri build
   ```

4. **Install Built Binary**:
   ```bash
   # After building, binary is at:
   # src-tauri/target/release/wallpaper-engine-browser

   sudo cp src-tauri/target/release/wallpaper-engine-browser /usr/local/bin/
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

## 📁 Project Structure

```
wallpaper-engine-browser/
├── src-tauri/              # Rust backend
│   ├── src/
│   │   ├── steam/          # Steam Workshop API & SteamCMD
│   │   │   ├── api.rs      # Workshop API client
│   │   │   ├── steamcmd.rs # Download manager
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

## 🔌 Tauri API Reference

### Workshop Commands

```typescript
import { invoke } from '@tauri-apps/api/core';

// Search workshop
const items = await invoke('search_workshop', {
  query: 'anime',
  page: 1,
  perPage: 50,
  tags: ['Anime', 'Girls']
});

// Get popular items
const popular = await invoke('get_popular_workshop', { count: 20 });

// Download wallpaper
const path = await invoke('download_wallpaper', { workshopId: '12345' });
```

### Wallpaper Control

```typescript
// Start wallpaper
await invoke('start_wallpaper', { wallpaperPath: '/path/to/wallpaper' });

// Pause/Resume
await invoke('pause_wallpaper');
await invoke('resume_wallpaper');

// Stop
await invoke('stop_wallpaper');

// Check status
const isRunning = await invoke('is_wallpaper_running');
```

### Library Management

```typescript
// Add to library
const id = await invoke('add_to_library', {
  wallpaper: {
    workshopId: '12345',
    title: 'Cool Wallpaper',
    description: 'Description',
    author: 'Author',
    filePath: '/path',
    previewPath: '/preview.jpg',
    tags: ['anime', 'girls']
  }
});

// List library
const wallpapers = await invoke('list_library', {
  filter: {
    query: 'anime',
    favoriteOnly: false,
    tags: [],
    collectionId: null
  }
});

// Toggle favorite
await invoke('toggle_favorite', { id: 1 });
```

### Collections

```typescript
// Create collection
const collectionId = await invoke('create_collection', { name: 'Favorites' });

// Add to collection
await invoke('add_to_collection', {
  collectionId: 1,
  wallpaperId: 5
});

// List collections
const collections = await invoke('list_collections');
```

### System Service

```typescript
// Check status
const status = await invoke('get_service_status');
// Returns: { installed: boolean, enabled: boolean, running: boolean }

// Enable auto-start
await invoke('enable_service');
await invoke('disable_service');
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

# Frontend tests
npm test
```

## 🐛 Troubleshooting

### "Search requires a Steam API key"

- **Issue**: Workshop search returns "Forbidden" error
- **Cause**: Steam's search API requires authentication
- **Solution**:
  1. Get API key from [https://steamcommunity.com/dev/apikey](https://steamcommunity.com/dev/apikey)
  2. Create `.env` file: `cp .env.example .env`
  3. Add your key: `STEAM_API_KEY=your_key_here`
  4. Restart with: `./run-dev.sh`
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
- Review logs: `journalctl --user -u wallpaper-engine-browser`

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
