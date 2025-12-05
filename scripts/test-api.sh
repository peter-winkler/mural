#!/bin/bash
# Quick test of the Steam API integration

echo "Testing Steam Workshop API..."
echo ""

echo "1. Testing GetPublishedFileDetails (should work without API key):"
curl -s "https://api.steampowered.com/ISteamRemoteStorage/GetPublishedFileDetails/v1/" \
  -d "itemcount=1" \
  -d "publishedfileids[0]=3509243656" | python3 -m json.tool | head -20
echo ""

echo "2. Testing QueryFiles WITH API key:"
# Load API key from .env file
if [ -f .env ]; then
    source .env
fi
curl -s "https://api.steampowered.com/IPublishedFileService/QueryFiles/v1/" \
  -d "key=${STEAM_API_KEY}" \
  -d "appid=431960" \
  -d "numperpage=1" \
  -d "return_vote_data=1" \
  -d "return_tags=1" \
  -d "return_previews=1" | head -50
echo ""
