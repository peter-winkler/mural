#!/bin/bash
# Development launcher with environment variables

# Load .env file if it exists
if [ -f .env ]; then
    set -a  # automatically export all variables
    source .env
    set +a
    echo "✓ Loaded environment variables from .env"
    echo "  STEAM_API_KEY: ${STEAM_API_KEY:0:8}..."  # Show first 8 chars
else
    echo "⚠ Warning: .env file not found. Create one from .env.example"
    echo "  Search functionality will be limited without STEAM_API_KEY"
fi

# Run the development server
echo "Starting development server..."
npm run tauri dev
