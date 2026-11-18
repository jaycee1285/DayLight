#!/usr/bin/env bash
#
# Build a signed Android APK for Svelte-Tauri projects
#
# Usage:
#   nix develop
#   ./release-apk.sh              # Run from project root
#   ./release-apk.sh /path/to/repo  # Or specify path
#
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

if [[ "${DAYLIGHT_RELEASE_IN_NIX:-}" != "1" ]]; then
  exec nix develop "$SCRIPT_DIR" --command env DAYLIGHT_RELEASE_IN_NIX=1 \
    "$SCRIPT_DIR/release-apk.sh" "$@"
fi

REPO_PATH="${1:-$SCRIPT_DIR}"
cd "$REPO_PATH"

REPO=$(basename "$(pwd)")

# Android SDK/NDK paths are provided by the Nix development shell.
: "${ANDROID_HOME:?Android SDK environment missing; run through nix develop}"
: "${ANDROID_SDK_ROOT:?Android SDK root environment missing; run through nix develop}"
: "${NDK_HOME:?Android NDK environment missing; run through nix develop}"
ANDROID_SDK="$ANDROID_HOME"
NDK_PATH="$NDK_HOME"

# Verify this looks like a Tauri project
if [[ ! -f "src-tauri/tauri.conf.json" ]]; then
  echo "Error: Not a Tauri project (missing src-tauri/tauri.conf.json)"
  exit 1
fi

if [[ ! -d "src-tauri/gen/android" ]]; then
  echo "Error: No Android target (missing src-tauri/gen/android)"
  echo "Run: bun run tauri android init"
  exit 1
fi

echo "==> Building $REPO APK"

# Verify NDK exists
if [[ ! -d "$NDK_PATH" ]]; then
  echo "Error: NDK not found at $NDK_PATH"
  exit 1
fi

# Set Android environment
export ANDROID_HOME="$ANDROID_SDK"
export ANDROID_SDK_ROOT="$ANDROID_SDK"
export NDK_HOME="$NDK_PATH"

# Clean frontend and Android build caches
rm -rf .svelte-kit build node_modules/.vite src-tauri/gen/android/app/build src-tauri/gen/android/.gradle
# Force Cargo to re-embed frontend assets (generate_context! doesn't track build/ changes)
rm -rf src-tauri/target/aarch64-linux-android/release/build/

# Build frontend
bun run build

# Build Android APK
bun run tauri android build

# Sign APK
UNSIGNED_APK="src-tauri/gen/android/app/build/outputs/apk/universal/release/app-universal-release-unsigned.apk"

if [[ ! -f "$UNSIGNED_APK" ]]; then
  echo "Error: Unsigned APK not found at $UNSIGNED_APK"
  exit 1
fi

if [[ ! -f "debug.keystore" ]]; then
  echo "Warning: No debug.keystore found, creating one..."
  keytool -genkey -v -keystore debug.keystore -alias androiddebugkey \
    -keyalg RSA -keysize 2048 -validity 10000 \
    -storepass android -keypass android \
    -dname "CN=Debug,O=Debug,C=US"
fi

# Find latest build-tools version
BUILD_TOOLS=$(ls -1 "$ANDROID_SDK/build-tools/" | sort -V | tail -1)
if [[ -z "$BUILD_TOOLS" ]]; then
  echo "Error: No build-tools found in $ANDROID_SDK/build-tools/"
  exit 1
fi

"$ANDROID_SDK/build-tools/$BUILD_TOOLS/apksigner" sign \
  --ks debug.keystore --ks-pass pass:android \
  --out "$REPO.apk" \
  "$UNSIGNED_APK"

echo "==> Done: $(pwd)/$REPO.apk"
