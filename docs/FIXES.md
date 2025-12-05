# Bug Fixes - Wallpaper Display Issue

## Problem
No wallpapers were showing in the interface when browsing the Workshop.

## Root Cause
1. **Steam API Authentication**: The `IPublishedFileService/QueryFiles` endpoint requires a Steam Web API key for searching
2. **Data Type Mismatch**: The `file_size` field in the Steam API response is returned as a string, but our struct expected a `u64`

## Solutions Implemented

### 1. Fixed Data Deserialization (src-tauri/src/steam/api.rs:15-38)
```rust
// Added custom deserializer for file_size field
#[serde(deserialize_with = "deserialize_number_from_string")]
pub file_size: u64,

fn deserialize_number_from_string<'de, D>(deserializer: D) -> Result<u64, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let s = String::deserialize(deserializer)?;
    s.parse::<u64>().map_err(|_| Error::invalid_value(Unexpected::Str(&s), &"a number string"))
}
```

### 2. Implemented Fallback for Popular Wallpapers (src-tauri/src/steam/api.rs:193-236)
- Without an API key, the app now uses `ISteamRemoteStorage/GetPublishedFileDetails` endpoint with curated popular workshop IDs
- These IDs are scraped from the Steam Community trending page
- Displays 20 real, currently popular wallpapers without authentication

### 3. Added User-Friendly Error Messages (src/components/WorkshopBrowser.tsx)
- Shows clear error message when search fails due to missing API key
- Suggests using popular wallpapers view as alternative
- Informs users they can add an API key in Settings (future feature)

## Testing

Both frontend and backend compile successfully:
```bash
# Frontend
npm run build  # ✓ Success

# Backend
cargo check    # ✓ Success (warnings only about unused code)
```

## Current Behavior

1. **Popular View** (default): Shows 20 trending wallpapers from Steam Community
2. **Search View**: Requires Steam API key (shows helpful error message)
3. **Wallpaper Details**: Full information displayed from Steam API
4. **Download/Apply**: Functionality ready once wallpapers load

## API Key Integration (src-tauri/src/lib.rs:379-384)

**Implemented**: Environment variable support for Steam API key
```rust
// Read Steam API key from environment variable
let api_key = std::env::var("STEAM_API_KEY").ok();
if api_key.is_none() {
    log::warn!("STEAM_API_KEY not set. Search functionality will be limited to popular wallpapers.");
}
let workshop_client = WorkshopClient::new(api_key);
```

**Configuration Files**:
- `.env.example` - Template for environment variables
- `.env` - User's actual API key (git-ignored)
- `run-dev.sh` - Development launcher that loads .env file
- `.gitignore` - Updated to exclude .env file

**Usage**:
1. Get API key from: https://steamcommunity.com/dev/apikey
2. Copy `.env.example` to `.env`
3. Add your key: `STEAM_API_KEY=your_key_here`
4. Run with: `./run-dev.sh`

**Benefits**:
- No hardcoded API keys in source code
- API key not committed to version control
- Easy to change without recompiling
- Clear documentation for users

## Future Enhancements (Optional)

1. **Settings UI for API Key**: Add input field in Settings tab
2. **API Key Storage**: Store encrypted key in database
3. **Validation**: Test API key validity on input
