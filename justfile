# Mural justfile — run `just` to see available recipes

# Default: list recipes
default:
    @just --list

# ── Dev ────────────────────────────────────────────────────────────────────────

# Start the app in dev mode (loads .env for STEAM_API_KEY)
dev:
    MURAL_RUNTIME_PATH="mural-runtime/target/debug/mural-runtime" ./run-dev.sh

# Start with webkit dmabuf renderer disabled (workaround for some GPU crashes)
dev-safe:
    WEBKIT_DISABLE_DMABUF_RENDERER=1 ./run-dev.sh

# Start HTTP bridge only (no GUI, for browser debugging at http://127.0.0.1:3030)
dev-bridge:
    cd src-tauri && cargo run --no-default-features --features http-bridge

# ── Build ──────────────────────────────────────────────────────────────────────

# Build production binary
build:
    npm run tauri build

# Build debug binary only (no bundling)
build-debug:
    cd src-tauri && cargo build

# ── Check ──────────────────────────────────────────────────────────────────────

# Run all checks (TypeScript + Rust)
check: check-ts check-rust

# TypeScript type check
check-ts:
    npx tsc --noEmit

# Rust check (fast, no codegen)
check-rust:
    cd src-tauri && cargo check

# Rust clippy lints
lint:
    cd src-tauri && cargo clippy -- -D warnings

# ── Test ───────────────────────────────────────────────────────────────────────

# Run all Rust tests
test:
    cd src-tauri && cargo test

# Run a specific test by name
test-filter name:
    cd src-tauri && cargo test {{ name }}

# ── Preview tool ───────────────────────────────────────────────────────────────

# Preview a wallpaper in the browser with live log streaming.
# Usage: just preview <wallpaper_dir>
# Example: just preview ~/.local/share/mural/created/群樱守望4k
preview wallpaper_dir:
    cd src-tauri && cargo run --bin preview -- {{ wallpaper_dir }}

# ── Store Worker ───────────────────────────────────────────────────────────────

# Start store worker locally
worker-dev:
    cd store-worker && npx wrangler dev

# Deploy store worker to Cloudflare
worker-deploy:
    cd store-worker && npx wrangler deploy

# Apply D1 schema migrations
worker-migrate:
    cd store-worker && npx wrangler d1 execute mural-store --file schema.sql
