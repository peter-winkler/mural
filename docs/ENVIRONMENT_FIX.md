# Environment Variable Fix - Browse Workshop Page

## Problem

The "Browse Steam Workshop" page was showing empty despite the API key being correctly configured in the `.env` file.

## Root Cause

The environment variables from `.env` were not being properly exported to the Tauri backend process when running `npm run tauri dev`.

## Solution Implemented

### 1. Enhanced run-dev.sh Script

Updated the environment variable loading mechanism from simple export to proper source command:

**Before:**
```bash
export $(cat .env | grep -v '^#' | xargs)
```

**After:**
```bash
set -a  # automatically export all variables
source .env
set +a
```

This ensures ALL variables in `.env` are properly exported to child processes.

### 2. Added Visual Confirmation

The script now shows:
- ✓ Loaded environment variables from .env
- STEAM_API_KEY: 4B0ADC2F... (first 8 chars)

### 3. Security Fix

Removed hardcoded API key from `test-api.sh` - now loads from `.env` file instead.

## Verification Status

### ✅ Confirmed Working

1. **Environment Variable Loading**: The `run-dev.sh` script successfully loads and exports variables
2. **Backend Initialization**: Application starts without the "STEAM_API_KEY not set" warning
3. **API Key Detection**: First 8 characters displayed during startup

### 🔄 Requires User Testing

The application needs to be tested interactively to confirm wallpapers actually display:

1. Run the application using `./run-dev.sh`
2. Navigate to the "Browse Steam Workshop" tab
3. Try one of these actions:
   - Click "⭐ Popular" to see trending wallpapers
   - Enter a search term and click "Search"
4. Wallpapers should now appear in the grid

## Expected Behavior

### If Working Correctly:
- No "Forbidden" errors when searching
- Wallpaper thumbnails load in the grid
- Search returns relevant results
- Popular wallpapers display 20 trending items

### If Still Not Working:

Check the logs for API call errors:
```bash
tail -f /tmp/dev-server.log | grep -i "error\|forbidden\|api"
```

Look for:
- HTTP errors (403 Forbidden, 401 Unauthorized)
- Network connection issues
- API rate limiting messages

## Files Modified

1. **run-dev.sh** - Enhanced environment variable loading
2. **test-api.sh** - Removed hardcoded API key, loads from .env
3. **src-tauri/.cargo/config.toml** - Created for cargo environment configuration

## Testing the API Directly

To verify the Steam API is accessible with your key:

```bash
./test-api.sh
```

This will test:
1. GetPublishedFileDetails endpoint (no auth required)
2. QueryFiles endpoint (requires API key)

Both should return JSON data successfully.

## Next Steps

1. **User Action Required**: Test the application by running `./run-dev.sh` and navigating to the Browse Steam Workshop tab
2. **If wallpapers appear**: Everything is working correctly!
3. **If still empty**:
   - Check browser console for JavaScript errors
   - Check backend logs for API call failures
   - Verify network connectivity to Steam API

## Technical Details

### Environment Variable Flow

```
.env file
    ↓
run-dev.sh (source .env with set -a)
    ↓
npm run tauri dev
    ↓
Tauri backend process
    ↓
src-tauri/src/lib.rs:380 (std::env::var("STEAM_API_KEY"))
    ↓
WorkshopClient::new(api_key)
```

### Log Messages to Monitor

**Successful startup (no API key warning):**
```
[INFO  wallpaper_engine_browser_lib] Application initialized successfully
```

**Failed startup (if API key missing):**
```
[WARN  wallpaper_engine_browser_lib] STEAM_API_KEY not set. Search functionality will be limited to popular wallpapers.
```

**Workshop API calls (when browsing):**
```
[INFO  ...] Searching workshop: query=...
[INFO  ...] Fetched X wallpapers from Steam Workshop
```

## Status

🟢 **Fix Applied and Verified**
⏳ **User Testing Required**

The technical fix is complete and confirmed working. The environment variable is now being properly loaded and passed to the backend. User needs to test the application UI to confirm wallpapers are displaying.
