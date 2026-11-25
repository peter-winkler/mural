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

# ── Build and install ─────────────────────────────────────────────────────────

# Build the native runtime and app without creating a distro bundle.
build:
    CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}" cargo build --manifest-path mural-runtime/Cargo.toml --release
    CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}" npx tauri build --no-bundle

# Install into ~/.local, or another prefix: `just install /usr/local`.
install PREFIX=(env_var("HOME") + "/.local"): build
    install -d "{{PREFIX}}/bin" "{{PREFIX}}/lib/mural/webext" "{{PREFIX}}/share/applications" "{{PREFIX}}/share/icons/hicolor/32x32/apps" "{{PREFIX}}/share/icons/hicolor/128x128/apps" "{{PREFIX}}/share/icons/hicolor/256x256/apps"
    install -m 755 "${CARGO_TARGET_DIR:-$PWD/target}/release/mural" "{{PREFIX}}/bin/mural"
    install -m 755 "${CARGO_TARGET_DIR:-$PWD/target}/release/mural-runtime" "{{PREFIX}}/lib/mural/mural-runtime"
    install -m 644 "$(env -u MURAL_WEBEXT_DIR "${CARGO_TARGET_DIR:-$PWD/target}/release/mural-runtime" --print-webext-dir)/libmuralwebext.so" "{{PREFIX}}/lib/mural/webext/libmuralwebext.so"
    install -m 644 packaging/mural.desktop "{{PREFIX}}/share/applications/mural.desktop"
    install -m 644 src-tauri/icons/32x32.png "{{PREFIX}}/share/icons/hicolor/32x32/apps/mural.png"
    install -m 644 src-tauri/icons/128x128.png "{{PREFIX}}/share/icons/hicolor/128x128/apps/mural.png"
    install -m 644 src-tauri/icons/icon.png "{{PREFIX}}/share/icons/hicolor/256x256/apps/mural.png"

# Remove files installed by `just install`.
uninstall PREFIX=(env_var("HOME") + "/.local"):
    rm -f "{{PREFIX}}/bin/mural" "{{PREFIX}}/lib/mural/mural-runtime" "{{PREFIX}}/lib/mural/webext/libmuralwebext.so" "{{PREFIX}}/share/applications/mural.desktop"
    rm -f "{{PREFIX}}/share/icons/hicolor/32x32/apps/mural.png" "{{PREFIX}}/share/icons/hicolor/128x128/apps/mural.png" "{{PREFIX}}/share/icons/hicolor/256x256/apps/mural.png"
    rmdir --ignore-fail-on-non-empty "{{PREFIX}}/lib/mural/webext" "{{PREFIX}}/lib/mural" 2>/dev/null || true

# Generate Flatpak Cargo and npm source manifests (requires the generator tools).
flatpak-sources:
    @command -v flatpak-cargo-generator >/dev/null || { echo "Install flatpak-cargo-generator to generate packaging/flatpak/cargo-sources.json" >&2; exit 1; }
    @command -v flatpak-node-generator >/dev/null || { echo "Install flatpak-node-generator to generate packaging/flatpak/node-sources.json" >&2; exit 1; }
    flatpak-cargo-generator Cargo.lock -o packaging/flatpak/cargo-sources.json
    flatpak-node-generator npm package-lock.json -o packaging/flatpak/node-sources.json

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
    cd crates/mural-audio && cargo test
    cd mural-runtime && cargo test
    cd src-tauri && cargo test

# Run a specific test by name
test-filter name:
    cd src-tauri && cargo test {{ name }}

# ── Preview tool ───────────────────────────────────────────────────────────────

# Preview a wallpaper in the browser with live log streaming.
# Example: just preview ~/.local/share/mural/created/<name>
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
