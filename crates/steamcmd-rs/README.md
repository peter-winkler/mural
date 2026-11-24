# steamcmd-rs

A Rust wrapper for SteamCMD with persistent authentication support.

## Overview

This library provides a clean, async Rust interface to SteamCMD with a focus on solving the authentication persistence problem. It implements a two-phase authentication approach that automatically uses cached Steam credentials when available, eliminating the need for repeated 2FA approvals.

## Features

- **🔐 Persistent Authentication**: Uses system keyring for secure credential storage
- **⚡ Cached Login Support**: Automatically tries cached credentials first (like system steamcmd)
- **👤 Anonymous Login**: Access public content without credentials
- **🔄 Async/Await**: Built on tokio for non-blocking operations
- **📦 Workshop Downloads**: Download Steam Workshop items with progress callbacks
- **🎮 App Management**: Install, update, and manage game servers
- **🌿 Beta Branches**: Install beta versions of apps
- **📁 Depot Downloads**: Download specific depots for modding
- **📜 Script Execution**: Run batch scripts for automation
- **💾 App Backup**: Backup installed applications
- **🛠️ Process Management**: Clean session lifecycle with proper cleanup
- **🔍 Output Parsing**: Intelligent parsing of SteamCMD output for state detection

## Installation

Add to your `Cargo.toml`:

```toml
[dependencies]
steamcmd-rs = { path = "../steamcmd-rs" }
tokio = { version = "1", features = ["full"] }
```

## Quick Start

```rust
use steamcmd_rs::SteamCmd;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Initialize SteamCMD
    let mut steam = SteamCmd::new().await?;

    // Authenticate (tries cached credentials first)
    steam.authenticate("username", "password", None).await?;

    // Download a workshop item
    let path = steam.download_workshop_item(431960, "123456").await?;
    println!("Downloaded to: {:?}", path);

    // Clean shutdown
    steam.close().await?;

    Ok(())
}
```

## Authentication Flow

The library implements a **two-phase authentication** approach:

### Phase 1: Cached Credentials (7-8 seconds)
```
login username
→ Waits for "Logged in OK"
→ Uses loginusers.vdf + ssfn* files if available
```

### Phase 2: Password Login (fallback)
```
login username password [2fa_code]
→ May require Steam Guard Mobile approval
→ Creates cached credential files for future use
```

## Workshop Downloads

Download Steam Workshop items for any game that supports the Steam Workshop.

### Basic Usage

```rust
use steamcmd_rs::SteamCmd;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut steam = SteamCmd::new().await?;
    steam.authenticate("username", "password", None).await?;

    // Download Wallpaper Engine wallpaper
    let path = steam.download_workshop_item(431960, "1172572378").await?;
    println!("Downloaded to: {:?}", path);

    steam.close().await?;
    Ok(())
}
```

### Multiple Downloads

Download multiple workshop items sequentially:

```rust
let workshop_ids = vec!["1172572378", "1234567890", "9876543210"];

for id in workshop_ids {
    match steam.download_workshop_item(431960, id).await {
        Ok(path) => println!("✓ Downloaded {} to {:?}", id, path),
        Err(e) => println!("✗ Failed to download {}: {}", id, e),
    }
}
```

### Download Location

Workshop items are downloaded to:
```
~/.steam/steamcmd/steamapps/workshop/content/<app_id>/<workshop_id>/
```

For Wallpaper Engine (app_id 431960):
```
~/.steam/steamcmd/steamapps/workshop/content/431960/<workshop_id>/
```

### Important Notes

1. **Authentication Required**: You must call `authenticate()` before downloading workshop items
2. **No Subscription**: SteamCMD downloads items but doesn't "subscribe" like the Steam client
3. **No Auto-Updates**: Downloaded items won't auto-update; you must re-download for updates
4. **Game Ownership**: Your account must own the game to download its workshop items
5. **Download Timeout**: Default timeout is 120 seconds per item

## Anonymous Login

For public content like game servers, use anonymous login:

```rust
use steamcmd_rs::SteamCmd;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut steam = SteamCmd::new().await?;

    // Login anonymously
    steam.login_anonymous().await?;

    // Now you can install public game servers
    let result = steam.app_update(740, None).await?; // CS:GO server

    steam.close().await?;
    Ok(())
}
```

## App Management

Install and update game servers and apps:

```rust
use steamcmd_rs::{SteamCmd, AppUpdateOptions};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut steam = SteamCmd::new().await?;
    steam.login_anonymous().await?;

    // Install with validation
    let options = AppUpdateOptions::new().validate();
    let result = steam.app_update(730, Some(options)).await?;

    // Install a beta branch
    let beta_options = AppUpdateOptions::new()
        .validate()
        .beta("experimental");
    let result = steam.app_update(730, Some(beta_options)).await?;

    // Get app info
    let info = steam.app_info(730).await?;
    println!("Name: {}, Branches: {:?}", info.name, info.branches);

    // Check app status
    let status = steam.app_status(730).await?;
    println!("Status: {:?}", status);

    // List installed apps
    let apps = steam.apps_installed().await?;
    for app in apps {
        println!("{}: {}", app.app_id, app.name);
    }

    steam.close().await?;
    Ok(())
}
```

## Progress Callbacks

Track download progress:

```rust
use steamcmd_rs::SteamCmd;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut steam = SteamCmd::new().await?;
    steam.authenticate("user", "pass", None).await?;

    // Download with progress
    let result = steam.download_workshop_item_with_progress(
        431960,
        "1234567890",
        |progress| {
            println!("Progress: {:.1}%", progress.percent);
        }
    ).await?;

    steam.close().await?;
    Ok(())
}
```

## Script Execution

Run batch operations with scripts:

```rust
use steamcmd_rs::{SteamCmd, ScriptBuilder};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut steam = SteamCmd::new().await?;

    // Build and run a script
    let script = ScriptBuilder::new()
        .login_anonymous()
        .force_install_dir("/games/csgo")
        .app_update(740, true)  // CS:GO server with validation
        .quit();

    let result = steam.run_script_builder(&script).await?;
    println!("Commands executed: {}", result.commands_executed);

    steam.close().await?;
    Ok(())
}
```

## Depot Downloads

Download specific depots for modding or version rollback:

```rust
use steamcmd_rs::{SteamCmd, DepotDownloadOptions};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut steam = SteamCmd::new().await?;
    steam.authenticate("user", "pass", None).await?;

    // Download a specific depot
    let result = steam.download_depot(730, 731, None).await?;
    println!("Downloaded to: {:?}", result.download_path);

    // Download a specific manifest (historical version)
    let options = DepotDownloadOptions {
        manifest_id: Some("1234567890".to_string()),
        ..Default::default()
    };
    let result = steam.download_depot(730, 731, Some(options)).await?;

    steam.close().await?;
    Ok(())
}
```

## Testing Authentication

Run the interactive authentication test:

```bash
cd /mnt/archive/repos/steamcmd-rs
cargo run --example auth_test
```

This will:
1. Check for stored credentials in keyring
2. Test authentication (cached → password fallback)
3. Offer to store credentials for future use
4. Provide detailed logging of the authentication process

### Testing Workshop Downloads

Run the workshop download example:

```bash
STEAM_USERNAME="your_username" STEAM_PASSWORD="your_password" \
RUST_LOG=info cargo run --example test_workshop
```

This will:
1. Authenticate with Steam
2. Download a popular Wallpaper Engine wallpaper
3. Verify the download completed successfully
4. Show the download location

## API Reference

### `SteamCmd`

Main interface for SteamCMD operations.

#### Methods

##### `new() -> Result<Self>`
Create a new SteamCMD instance with default paths.

**Default Paths:**
- SteamCMD: `~/.steam/steamcmd/steamcmd.sh`
- Install directory: `~/.local/share/Steam`

##### `with_paths(steamcmd_path, install_dir) -> Result<Self>`
Create with custom paths.

##### `authenticate(username, password, two_factor) -> Result<()>`
Authenticate with Steam. Automatically tries cached credentials first.

**Arguments:**
- `username`: Steam username
- `password`: Steam password
- `two_factor`: Optional 2FA code (or None for Steam Guard Mobile)

##### `download_workshop_item(app_id, workshop_id) -> Result<PathBuf>`
Download a Steam Workshop item.

##### `download_workshop_item_with_progress(app_id, workshop_id, callback) -> Result<DownloadResult>`
Download with progress callback.

##### `login_anonymous() -> Result<()>`
Login anonymously for public content.

##### `app_update(app_id, options) -> Result<AppUpdateResult>`
Install or update an app.

##### `app_update_with_progress(app_id, options, callback) -> Result<AppUpdateResult>`
Install with progress tracking.

##### `app_info(app_id) -> Result<AppInfo>`
Get app metadata (name, depots, branches).

##### `app_status(app_id) -> Result<AppStatus>`
Check if app is installed/needs update.

##### `apps_installed() -> Result<Vec<InstalledApp>>`
List all installed apps.

##### `download_depot(app_id, depot_id, options) -> Result<DepotDownloadResult>`
Download a specific depot.

##### `app_backup(app_id, backup_path, max_size_mb) -> Result<PathBuf>`
Create an app backup.

##### `workshop_status(app_id) -> Result<WorkshopStatus>`
Get workshop download queue status.

##### `workshop_build(config_file) -> Result<WorkshopBuildResult>`
Build and upload a workshop item.

##### `run_script(script_path) -> Result<ScriptResult>`
Execute a script file.

##### `run_script_builder(builder) -> Result<ScriptResult>`
Execute a script from a builder.

##### Credential Management

- `store_credentials(username, password) -> Result<()>`: Store in system keyring
- `load_credentials() -> Result<(String, String)>`: Load from keyring
- `has_stored_credentials() -> bool`: Check if credentials exist
- `delete_credentials() -> Result<()>`: Delete from keyring
- `is_authenticated() -> bool`: Check authentication status
- `is_anonymous() -> bool`: Check if logged in anonymously

##### `close() -> Result<()>`
Gracefully shutdown the SteamCMD session.

## Architecture

### Components

```
steamcmd-rs/
├── src/
│   ├── lib.rs           # Public API & SteamCmd struct
│   ├── session.rs       # Process management
│   ├── auth.rs          # Authentication logic
│   ├── credentials.rs   # Keyring storage
│   ├── output.rs        # Output parsing
│   ├── apps.rs          # App management (install, update, info)
│   ├── workshop.rs      # Workshop downloads & building
│   └── script.rs        # Script execution
├── examples/
│   ├── auth_test.rs     # Interactive auth test
│   ├── test_workshop.rs # Workshop download test
│   └── download.rs      # App management example
└── tests/
    └── integration.rs   # Integration tests
```

### Key Design Decisions

1. **No Arc<Mutex<Option<T>>>**: Simple, direct ownership model
2. **Separate Authentication**: Explicit `authenticate()` before downloads
3. **Custom Error Types**: Clear error handling with thiserror
4. **Async-First**: Built on tokio from the ground up
5. **Testable**: Designed for unit and integration testing

## Integration with Wallpaper Engine Browser

See `INTEGRATION.md` for detailed integration guide.

### Quick Integration Steps

1. **Add Dependency** in `src-tauri/Cargo.toml`:
```toml
[dependencies]
steamcmd-rs = { path = "../../steamcmd-rs" }
```

2. **Replace Steam Module**: Replace existing `src-tauri/src/steam/` module with calls to steamcmd-rs

3. **Update Tauri Commands**: Modify download commands to use new API

4. **Test**: Run authentication test, then integrate with main app

## Troubleshooting

### Authentication Fails
- Double-check username and password
- Verify 2FA code if provided
- Approve login via Steam Guard Mobile
- Check logs with `RUST_LOG=info`

### Cached Login Not Working
- Ensure loginusers.vdf exists at `~/.local/share/Steam/config/loginusers.vdf`
- Check for ssfn* files in the same directory
- Try manual authentication once to create cached files

### Process Hangs
- Check that SteamCMD path is correct
- Verify SteamCMD is executable
- Look for zombie processes: `ps aux | grep steamcmd`

## Logging

Enable logging with environment variable:

```bash
RUST_LOG=info cargo run --example auth_test
RUST_LOG=debug cargo run --example auth_test  # More detailed
```

## Development

### Run Tests
```bash
cargo test
```

### Build Documentation
```bash
cargo doc --open
```

### Check Code
```bash
cargo clippy
cargo fmt
```

## License

MIT

## Author

Peter Winkler

## Related

- [Main Project: linux-wallpaperengine-browser](../linux-wallpaperengine-browser)
- [SteamCMD Documentation](https://developer.valvesoftware.com/wiki/SteamCMD)
