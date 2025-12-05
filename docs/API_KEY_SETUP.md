# Steam API Key Setup Guide

## ✅ Integration Complete

Your Steam API key has been successfully integrated into the application using environment variables.

## 🔑 Your API Key

Your API key is already configured in the `.env` file:
```
STEAM_API_KEY=4B0ADC2F4719CA6AC29B8BBCFAE317FD
```

## 🚀 How to Run

### Development Mode (Recommended)

Use the provided launcher script that automatically loads your API key:

```bash
./run-dev.sh
```

This script:
1. Loads environment variables from `.env`
2. Starts the development server with API key enabled
3. Enables full search functionality

### Alternative Method

You can also set the environment variable manually:

```bash
export STEAM_API_KEY=4B0ADC2F4719CA6AC29B8BBCFAE317FD
npm run tauri dev
```

### Production Build

For production builds, the API key will be read from the environment at runtime:

```bash
npm run tauri build

# Run the built binary with API key
STEAM_API_KEY=4B0ADC2F4719CA6AC29B8BBCFAE317FD ./src-tauri/target/release/wallpaper-engine-browser
```

## 🧪 Testing Search Functionality

1. **Launch the app**: `./run-dev.sh`
2. **Navigate to Workshop tab**
3. **Try searching**:
   - Enter a search term (e.g., "anime", "landscape", "cyberpunk")
   - Click "Search" button
   - Results should appear without "Forbidden" error

4. **Browse Popular** (works with or without API key):
   - Click "⭐ Popular" button
   - Should show 20 curated popular wallpapers

## 📝 What Changed

### Files Modified

1. **src-tauri/src/lib.rs** (lines 379-384)
   - Added environment variable reading
   - Added warning log when API key is missing
   - Passes API key to WorkshopClient

2. **.env** (created)
   - Contains your actual API key
   - Git-ignored for security

3. **.env.example** (created)
   - Template for other users
   - Safe to commit to git

4. **run-dev.sh** (created)
   - Convenience script to load .env
   - Automatically exports environment variables

5. **.gitignore** (updated)
   - Added `.env` to prevent committing API keys

6. **README.md** (updated)
   - Added API key setup section
   - Updated installation instructions
   - Added troubleshooting for API key issues

## 🔒 Security

- ✅ API key stored in `.env` file (git-ignored)
- ✅ Not hardcoded in source code
- ✅ Can be changed without recompiling
- ✅ Template provided in `.env.example`
- ✅ Clear documentation for users

## 🐛 Troubleshooting

### "Search requires a Steam API key" error

**Cause**: Environment variable not loaded

**Solutions**:
1. Use `./run-dev.sh` instead of `npm run tauri dev`
2. Verify `.env` file exists: `cat .env`
3. Check API key is set: `echo $STEAM_API_KEY`
4. Restart the application after creating `.env`

### Search still not working

1. **Verify API key is valid**:
   ```bash
   curl "https://api.steampowered.com/IPublishedFileService/QueryFiles/v1/?key=4B0ADC2F4719CA6AC29B8BBCFAE317FD&appid=431960&numperpage=1"
   ```
   Should return JSON, not "Forbidden"

2. **Check logs** for API key loading:
   - Look for: "STEAM_API_KEY not set" warning (bad)
   - Should not see this warning if .env is loaded correctly

3. **Restart the application** completely

## 📚 Next Steps (Optional)

Future enhancements you could add:

1. **Settings UI**: Add input field in Settings tab for API key
2. **Validation**: Test API key validity when entered
3. **Database Storage**: Store encrypted key in SQLite database
4. **Multiple Keys**: Support rotating between multiple API keys

## 🎉 Success Indicators

When everything is working correctly:

✅ No "Forbidden" errors when searching
✅ Search returns relevant results based on your query
✅ Can search with tags and filters
✅ Popular wallpapers still work as fallback
✅ No warning in logs about missing API key

Enjoy your fully functional wallpaper browser! 🖼️
