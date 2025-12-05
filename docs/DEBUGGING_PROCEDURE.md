# Puppeteer Debugging Procedure

## Overview
This document outlines the procedure for debugging the Wallpaper Engine Browser application using Puppeteer MCP tools.

## Prerequisites
- HTTP Bridge feature implemented and compiled
- Backend running separately from frontend
- Puppeteer MCP server available
- **Steam API Key configured** (see Configuration section below)

## Configuration

### Steam API Key Setup
The application requires a Steam API key to search and browse Workshop wallpapers.

1. **Copy the example configuration**:
   ```bash
   cp .env.example .env
   ```

2. **Get your Steam API key**:
   - Visit https://steamcommunity.com/dev/apikey
   - Log in with your Steam account
   - Enter a domain name (can be anything, e.g., "localhost")
   - Copy your API key

3. **Update .env file**:
   ```bash
   # Edit .env and replace 'your_steam_api_key_here' with your actual key
   STEAM_API_KEY=your_actual_key_here
   ```

**Note**: The `.env` file is in `.gitignore` to prevent accidentally committing your API key.

## Setup Procedure

### 1. Start Backend with HTTP Bridge
```bash
cd /mnt/archive/repos/linux-wallpaperengine-browser/src-tauri
source ../.env  # Load environment variables
export STEAM_API_KEY  # Export for the backend
cargo run --no-default-features --features http-bridge
```

**Expected Output**:
```
[INFO] HTTP bridge server starting on http://127.0.0.1:3030
[INFO] 🌉 HTTP Bridge server listening on http://127.0.0.1:3030
[INFO] Browser can now access Tauri backend via HTTP!
```

### 2. Start Vite Dev Server
```bash
cd /mnt/archive/repos/linux-wallpaperengine-browser
npm run dev
```

**Expected Output**:
```
VITE v7.2.2 ready in XXX ms
➜ Local: http://localhost:1420/
```

### 3. Navigate with Puppeteer
```
mcp__puppeteer__puppeteer_navigate(url: "http://localhost:1420")
```

## Debugging Workflow

### Taking Screenshots
```
mcp__puppeteer__puppeteer_screenshot(
  name: "descriptive-name",
  width: 1920,
  height: 1080
)
```

### Clicking Elements
```
mcp__puppeteer__puppeteer_click(selector: "button.popular")
```

### Filling Forms
```
mcp__puppeteer__puppeteer_fill(
  selector: "input[type='search']",
  value: "anime wallpaper"
)
```

### Evaluating JavaScript
```
mcp__puppeteer__puppeteer_evaluate(
  script: "document.querySelector('.error-message')?.textContent"
)
```

## Common Debugging Tasks

### 1. Verify HTTP Bridge Connection
**Check backend logs** for incoming HTTP requests:
```bash
# Look for log entries like:
[INFO] Steam API request: query_type=0, page=1, numperpage=20
```

### 2. Inspect API Calls
**Use browser console evaluation**:
```javascript
// Check if running in browser mode
window.__TAURI__ === undefined  // Should be true

// Verify bridge URL
import.meta.env.DEV  // Should be true
```

### 3. Test Specific API Endpoints
**Direct HTTP calls**:
```bash
curl -X POST http://127.0.0.1:3030/api/check_steam_installation \
  -H "Content-Type: application/json" \
  -d '{}'
```

### 4. Verify Wallpaper Loading
**Steps**:
1. Navigate to browse page
2. Click "Popular" button
3. Wait for wallpapers to load
4. Take screenshot to verify

**Expected Result**: Grid of wallpaper thumbnails with titles

## Environment Detection

The application automatically detects whether it's running in:
- **Tauri Context**: `window.__TAURI__` exists → Uses `invoke()` IPC
- **Browser Context**: `window.__TAURI__` undefined → Uses HTTP bridge

**Verification**:
```javascript
// In browser console
console.log('Tauri context:', typeof window.__TAURI__ !== 'undefined');
console.log('Should use bridge:', typeof window.__TAURI__ === 'undefined' && import.meta.env.DEV);
```

## Troubleshooting

### Backend Not Receiving Requests
1. Check backend is running: `ps aux | grep wallpaper-engine-browser`
2. Verify port 3030 is listening: `lsof -i :3030`
3. Check CORS headers are set correctly
4. Verify frontend is calling correct URL (http://127.0.0.1:3030/api)

### Frontend Not Loading
1. Check Vite dev server is running: `lsof -i :1420`
2. Verify no compilation errors in browser console
3. Check network tab for failed requests
4. Verify `src/utils/env.ts` is detecting browser context correctly

### API Calls Failing
1. Check backend logs for errors
2. Verify request payload format
3. Test endpoint directly with curl
4. Check for CORS errors in browser console

### STEAM_API_KEY Missing
**Symptom**: "STEAM_API_KEY not set" warning in logs

**Workaround**: Use "Popular" button instead of search, which doesn't require API key

**Solution**: Set environment variable:
```bash
export STEAM_API_KEY=your_steam_api_key_here
```

## Backend Logs to Monitor

Key log entries that indicate HTTP bridge is working:
- `HTTP bridge server listening on http://127.0.0.1:3030`
- `Steam API request: query_type=X, page=Y, numperpage=Z`
- `Found Steam installation at: /path/to/steam`
- `Detected running wallpaper with PID X and workshop ID: Y`

## Testing Checklist

- [ ] Backend starts without errors
- [ ] HTTP bridge server listening on port 3030
- [ ] Frontend dev server running on port 1420
- [ ] Puppeteer can navigate to http://localhost:1420
- [ ] Steam/SteamCMD status shows green checkmarks
- [ ] Popular wallpapers load when clicking "Popular" button
- [ ] Backend logs show incoming HTTP requests
- [ ] No CORS errors in browser console
- [ ] Can click on wallpapers to view details
- [ ] Can search for wallpapers (if STEAM_API_KEY set)

## Common Puppeteer Commands

### Navigation
```javascript
// Navigate to main page
mcp__puppeteer__puppeteer_navigate("http://localhost:1420")

// Navigate to specific route
mcp__puppeteer__puppeteer_navigate("http://localhost:1420/library")
```

### Screenshots
```javascript
// Full page screenshot
mcp__puppeteer__puppeteer_screenshot("full-page", 1920, 1080)

// Specific element screenshot
mcp__puppeteer__puppeteer_screenshot("wallpaper-grid", null, null, ".wallpaper-grid")
```

### Interactions
```javascript
// Click buttons
mcp__puppeteer__puppeteer_click("button.popular")
mcp__puppeteer__puppeteer_click("button.search")

// Fill search
mcp__puppeteer__puppeteer_fill("input[placeholder='Search wallpapers...']", "anime")

// Select dropdown
mcp__puppeteer__puppeteer_select("select", "Most Subscribed")

// Hover for tooltips
mcp__puppeteer__puppeteer_hover(".wallpaper-card:first-child")
```

### Console Evaluation
```javascript
// Get error messages
mcp__puppeteer__puppeteer_evaluate("document.querySelector('.error-message')?.textContent")

// Count wallpapers loaded
mcp__puppeteer__puppeteer_evaluate("document.querySelectorAll('.wallpaper-card').length")

// Check API mode
mcp__puppeteer__puppeteer_evaluate("window.__TAURI__ === undefined ? 'HTTP Bridge' : 'Tauri IPC'")
```

## Performance Monitoring

### Check HTTP Bridge Response Times
```bash
# Monitor backend logs for timing info
tail -f /path/to/backend.log | grep "Steam API request"
```

### Monitor Network Requests
```javascript
// In browser console
performance.getEntriesByType('resource')
  .filter(r => r.name.includes('127.0.0.1:3030'))
  .forEach(r => console.log(r.name, r.duration + 'ms'))
```

## Clean Shutdown

### Stop Backend
```bash
# Find and kill backend process
pkill -f "wallpaper-engine-browser"
```

### Stop Frontend
```bash
# Stop Vite dev server
# Press Ctrl+C in terminal running npm run dev
```

### Verify Ports Released
```bash
lsof -i :3030  # Should show nothing
lsof -i :1420  # Should show nothing
```
