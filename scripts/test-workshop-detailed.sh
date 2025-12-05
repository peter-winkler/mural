#!/bin/bash
# Detailed test of Steam Workshop API to debug empty wallpaper list

set -e

# Load API key from .env
if [ -f .env ]; then
    source .env
fi

if [ -z "$STEAM_API_KEY" ]; then
    echo "❌ STEAM_API_KEY not set"
    exit 1
fi

echo "✓ API Key loaded: ${STEAM_API_KEY:0:8}..."
echo ""

# Test 1: QueryFiles endpoint (what the app should be using)
echo "=== Test 1: QueryFiles (Search for Popular Wallpapers) ==="
echo "URL: https://api.steampowered.com/IPublishedFileService/QueryFiles/v1/"
echo ""

RESPONSE=$(curl -s -w "\nHTTP_STATUS:%{http_code}" \
  "https://api.steampowered.com/IPublishedFileService/QueryFiles/v1/" \
  --get \
  --data-urlencode "key=$STEAM_API_KEY" \
  --data-urlencode "appid=431960" \
  --data-urlencode "numperpage=5" \
  --data-urlencode "query_type=9" \
  --data-urlencode "return_vote_data=1" \
  --data-urlencode "return_tags=1" \
  --data-urlencode "return_previews=1")

HTTP_STATUS=$(echo "$RESPONSE" | grep "HTTP_STATUS:" | cut -d: -f2)
BODY=$(echo "$RESPONSE" | sed '/HTTP_STATUS:/d')

echo "HTTP Status: $HTTP_STATUS"
echo ""

if [ "$HTTP_STATUS" != "200" ]; then
    echo "❌ Request failed!"
    echo "$BODY"
    exit 1
fi

echo "✓ Request successful"
echo ""

# Parse and display results
echo "--- Raw Response (first 500 chars) ---"
echo "$BODY" | head -c 500
echo ""
echo ""

# Count wallpapers
COUNT=$(echo "$BODY" | python3 -c "
import sys, json
try:
    data = json.load(sys.stdin)
    details = data.get('response', {}).get('publishedfiledetails', [])
    print(len(details))
except:
    print('0')
")

echo "--- Summary ---"
echo "Wallpapers found: $COUNT"
echo ""

if [ "$COUNT" = "0" ]; then
    echo "❌ No wallpapers returned!"
    echo ""
    echo "Full response:"
    echo "$BODY" | python3 -m json.tool 2>/dev/null || echo "$BODY"
else
    echo "✓ Wallpapers retrieved successfully!"
    echo ""
    echo "--- Wallpaper List ---"
    echo "$BODY" | python3 -c "
import sys, json
try:
    data = json.load(sys.stdin)
    details = data.get('response', {}).get('publishedfiledetails', [])
    for i, item in enumerate(details, 1):
        title = item.get('title', 'Unknown')
        wid = item.get('publishedfileid', 'unknown')
        print(f'{i}. {title} (ID: {wid})')
except Exception as e:
    print(f'Error parsing: {e}')
"
fi

echo ""
echo "=== Test 2: GetPublishedFileDetails (Fallback Method) ==="
RESPONSE2=$(curl -s -w "\nHTTP_STATUS:%{http_code}" \
  "https://api.steampowered.com/ISteamRemoteStorage/GetPublishedFileDetails/v1/" \
  -d "itemcount=1" \
  -d "publishedfileids[0]=3509243656")

HTTP_STATUS2=$(echo "$RESPONSE2" | grep "HTTP_STATUS:" | cut -d: -f2)
BODY2=$(echo "$RESPONSE2" | sed '/HTTP_STATUS:/d')

echo "HTTP Status: $HTTP_STATUS2"

if [ "$HTTP_STATUS2" = "200" ]; then
    TITLE=$(echo "$BODY2" | python3 -c "
import sys, json
try:
    data = json.load(sys.stdin)
    details = data.get('response', {}).get('publishedfiledetails', [])
    if details:
        print(details[0].get('title', 'Unknown'))
except:
    pass
")
    if [ -n "$TITLE" ]; then
        echo "✓ Fallback method works: $TITLE"
    fi
fi

echo ""
echo "=== Diagnosis ==="

if [ "$COUNT" = "0" ]; then
    echo "⚠️  QueryFiles is returning 0 results"
    echo ""
    echo "Possible causes:"
    echo "1. API key doesn't have access to this endpoint"
    echo "2. Wrong parameters being sent"
    echo "3. Rate limiting or temporary API issue"
    echo ""
    echo "The app should fall back to GetPublishedFileDetails with curated IDs"
else
    echo "✓ API is working correctly"
    echo ""
    echo "If wallpapers still don't show in the app, check:"
    echo "1. Frontend is calling the search_workshop Tauri command"
    echo "2. Tauri command is receiving and processing the response"
    echo "3. Frontend is rendering the WorkshopItem objects"
fi
