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

# Kill any existing process on port 1420 (vite dev server)
if lsof -i :1420 >/dev/null 2>&1; then
    echo "⚠ Port 1420 in use, killing existing process..."
    lsof -ti :1420 | xargs kill -9 2>/dev/null
    sleep 1
fi

# Check Node.js version and use nvm if available
NODE_VERSION=$(node -v 2>/dev/null | sed 's/v//' | cut -d. -f1,2)
NODE_MAJOR=$(echo "$NODE_VERSION" | cut -d. -f1)
NODE_MINOR=$(echo "$NODE_VERSION" | cut -d. -f2)

# Vite requires Node.js 20.19+ or 22.12+
NEEDS_UPGRADE=false
if [ "$NODE_MAJOR" -eq 20 ] && [ "$NODE_MINOR" -lt 19 ]; then
    NEEDS_UPGRADE=true
elif [ "$NODE_MAJOR" -eq 22 ] && [ "$NODE_MINOR" -lt 12 ]; then
    NEEDS_UPGRADE=true
elif [ "$NODE_MAJOR" -lt 20 ]; then
    NEEDS_UPGRADE=true
fi

if [ "$NEEDS_UPGRADE" = true ]; then
    echo "⚠ Node.js $NODE_VERSION detected. Vite requires 20.19+ or 22.12+"

    # Try nvm
    if [ -s "$HOME/.nvm/nvm.sh" ]; then
        echo "  Attempting to use nvm..."
        source "$HOME/.nvm/nvm.sh"

        # Try to use a compatible version
        if nvm use 22 >/dev/null 2>&1 || nvm use 20 >/dev/null 2>&1 || nvm use lts >/dev/null 2>&1; then
            echo "✓ Switched to Node.js $(node -v)"
        else
            echo "  No compatible Node.js version found in nvm"
            echo "  Run: nvm install 22"
            exit 1
        fi
    # Try fnm
    elif command -v fnm >/dev/null 2>&1; then
        echo "  Attempting to use fnm..."
        eval "$(fnm env)"
        if fnm use 22 >/dev/null 2>&1 || fnm use 20 >/dev/null 2>&1; then
            echo "✓ Switched to Node.js $(node -v)"
        else
            echo "  No compatible Node.js version found in fnm"
            echo "  Run: fnm install 22"
            exit 1
        fi
    else
        echo "  Please upgrade Node.js or install nvm/fnm"
        exit 1
    fi
fi

# Run the development server
echo "Starting development server..."
npm run tauri dev
