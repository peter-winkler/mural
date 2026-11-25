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
    install -d "{{PREFIX}}/bin" "{{PREFIX}}/lib/mural/webext" "{{PREFIX}}/share/applications" "{{PREFIX}}/share/icons/hicolor/32x32/apps" "{{PREFIX}}/share/icons/hicolor/128x128/apps" "{{PREFIX}}/share/icons/hicolor/512x512/apps"
    install -m 755 "${CARGO_TARGET_DIR:-$PWD/target}/release/mural" "{{PREFIX}}/bin/mural"
    install -m 755 "${CARGO_TARGET_DIR:-$PWD/target}/release/mural-runtime" "{{PREFIX}}/lib/mural/mural-runtime"
    install -m 644 "$(env -u MURAL_WEBEXT_DIR "${CARGO_TARGET_DIR:-$PWD/target}/release/mural-runtime" --print-webext-dir)/libmuralwebext.so" "{{PREFIX}}/lib/mural/webext/libmuralwebext.so"
    install -m 644 packaging/mural.desktop "{{PREFIX}}/share/applications/mural.desktop"
    install -m 644 src-tauri/icons/32x32.png "{{PREFIX}}/share/icons/hicolor/32x32/apps/mural.png"
    install -m 644 src-tauri/icons/128x128.png "{{PREFIX}}/share/icons/hicolor/128x128/apps/mural.png"
    install -m 644 src-tauri/icons/icon.png "{{PREFIX}}/share/icons/hicolor/512x512/apps/mural.png"

# Remove files installed by `just install`.
uninstall PREFIX=(env_var("HOME") + "/.local"):
    rm -f "{{PREFIX}}/bin/mural" "{{PREFIX}}/lib/mural/mural-runtime" "{{PREFIX}}/lib/mural/webext/libmuralwebext.so" "{{PREFIX}}/share/applications/mural.desktop"
    rm -f "{{PREFIX}}/share/icons/hicolor/32x32/apps/mural.png" "{{PREFIX}}/share/icons/hicolor/128x128/apps/mural.png" "{{PREFIX}}/share/icons/hicolor/512x512/apps/mural.png"
    rmdir --ignore-fail-on-non-empty "{{PREFIX}}/lib/mural/webext" "{{PREFIX}}/lib/mural" 2>/dev/null || true

# Regenerate the Flatpak offline source manifests (run after any lockfile change).
# Uses flatpak-builder-tools from git via uv; both Cargo.lock files are merged.
flatpak-sources:
    #!/usr/bin/env bash
    set -euo pipefail
    tools="${XDG_CACHE_HOME:-$HOME/.cache}/mural/flatpak-builder-tools"
    [ -d "$tools" ] || git clone -q --depth 1 https://github.com/flatpak/flatpak-builder-tools.git "$tools"
    tmp=$(mktemp -d)
    for c in mural-runtime src-tauri; do
        uv run -q --with 'aiohttp>=3.9.5' --with PyYAML --with tomlkit python "$tools/cargo/flatpak-cargo-generator.py" "$c/Cargo.lock" -o "$tmp/$c.json"
    done
    python3 -c 'import json,sys; seen=set(); out=[s for f in sys.argv[1:] for s in json.load(open(f)) if not (json.dumps(s,sort_keys=True) in seen or seen.add(json.dumps(s,sort_keys=True)))]; json.dump(out,open("packaging/flatpak/cargo-sources.json","w"),indent=1)' "$tmp"/mural-runtime.json "$tmp"/src-tauri.json
    (cd "$tools/node" && uv run -q --with . flatpak-node-generator npm "{{justfile_directory()}}/package-lock.json" -o "{{justfile_directory()}}/packaging/flatpak/node-sources.json") >/dev/null
    rm -rf "$tmp"

# Build and install the Flatpak for the current user (build dirs live outside the repo).
flatpak:
    flatpak-builder --user --install --force-clean --state-dir="${XDG_CACHE_HOME:-$HOME/.cache}/mural/flatpak-builder" "${XDG_CACHE_HOME:-$HOME/.cache}/mural/flatpak-build" packaging/flatpak/com.mural.app.yml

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

# lwe vs Wallpaper Engine (wallpiper) comparison corpus; see tools/we-corpus/README.md
# e.g. `just we-corpus select`, `just we-corpus run --wallpiper-dir ...`, `just we-corpus report`
we-corpus *ARGS:
    python3 tools/we-corpus/we_corpus.py {{ARGS}}
