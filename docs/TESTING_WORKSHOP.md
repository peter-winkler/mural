# Workshop Browser Testing Guide

## Current Status

✅ Steam API is working (verified with test-workshop-detailed.sh)
✅ API key is loaded correctly
✅ Backend commands exist and are registered
⏳ Need to verify frontend-to-backend communication

## Testing Steps

### 1. Rebuild and Start the App

The logging code has been added. Restart the app:

```bash
# Stop any running instance
pkill -f wallpaper-engine-browser

# Start with logging
./run-dev.sh > /tmp/workshop-test.log 2>&1 &
```

### 2. Monitor the Logs

In a separate terminal, watch the logs in real-time:

```bash
tail -f /tmp/workshop-test.log | grep -i "popular\|search_workshop\|returned\|items"
```

### 3. Test the Browse Workshop Tab

1. Open the application window
2. Navigate to the "Browse Steam Workshop" tab
3. Click the "⭐ Popular" button
4. Check if wallpapers appear

### 4. What to Look For in Logs

**If the button is clicked**, you should see:
```
[INFO  ...] get_popular_workshop called: count=20
[INFO  ...] get_popular_workshop returned 20 items
[INFO  ...]   Item 1: Perfect Wallpaper-完美壁纸... (ID: 884307090)
[INFO  ...]   Item 2: Customizable Module Visualizer (ID: 1081733658)
[INFO  ...]   Item 3: 囍 (ID: 2358176341)
```

**If NO logs appear**: The frontend is not calling the Tauri command

**If you see "get_popular_workshop failed"**: There's an API error (check what it says)

## Quick Test Script

Run this to verify the API works outside the app:

```bash
./test-workshop-detailed.sh
```

Expected output:
```
✓ API is working correctly
Wallpapers found: 5
```

## Debugging Steps if Still Empty

### Step 1: Verify Command is Being Called

```bash
# Check logs for the command being called
grep "get_popular_workshop called" /tmp/workshop-test.log
```

**If you see this**: Command is being called, check next steps
**If you DON'T see this**: Frontend isn't calling the command

### Step 2: Check for Errors

```bash
# Look for any errors
grep -i "error\|failed" /tmp/workshop-test.log
```

### Step 3: Check Frontend Console

Open DevTools in the Tauri window:
- Right-click in the app
- Select "Inspect Element"
- Go to Console tab
- Look for JavaScript errors

### Step 4: Test with Browser DevTools

You can manually call the command from the browser console:

```javascript
// In the browser DevTools console
const { invoke } = window.__TAURI__.core;
invoke('get_popular_workshop', { count: 5 }).then(console.log);
```

This should print the wallpaper array to console.

## Expected Results from Manual Test

If everything is working, you should see an array like:

```javascript
[
  {
    publishedfileid: "884307090",
    title: "Perfect Wallpaper-完美壁纸...",
    description: "...",
    preview_url: "https://images.steamusercontent.com/...",
    ...
  },
  ...
]
```

## Common Issues

### Issue 1: "get_popular_workshop" not found

**Cause**: Command not registered in Tauri
**Check**: Look in lib.rs line 429 for `get_popular_workshop` in the invoke_handler list

### Issue 2: Empty array returned

**Cause**: API key issue or API error
**Fix**: Check logs for "get_popular_workshop failed" message

### Issue 3: No logs at all

**Cause**: Frontend not calling the command
**Check**: Inspect frontend code in WorkshopBrowser.tsx

### Issue 4: Frontend error "Cannot read property..."

**Cause**: Response structure mismatch
**Fix**: Check that WorkshopItem interface matches API response

## Files with Logging

1. **src-tauri/src/lib.rs**:
   - Line 40: `search_workshop` command logging
   - Line 86: `get_popular_workshop` command logging

2. **Test Scripts**:
   - `test-workshop-detailed.sh`: Verify API works
   - `test-api.sh`: Quick API test

## Next Steps After Testing

Based on the logs, we can determine:

1. **If logs show command called + items returned + no frontend display**:
   - Frontend rendering issue
   - Check WorkshopBrowser.tsx state management
   - Check if items are being set in React state

2. **If logs show command called + error**:
   - Backend API issue
   - Check error message for details
   - Verify API key is correct

3. **If NO logs appear**:
   - Frontend not triggering command
   - Check onClick handler in WorkshopBrowser.tsx
   - Verify Tauri invoke is working

## Rebuilding After Code Changes

If you make any Rust changes:

```bash
# Full rebuild
cargo clean
./run-dev.sh
```

If you make TypeScript/React changes:
- Hot reload should work automatically
- Just save the file and it'll rebuild frontend only
