#!/usr/bin/env bash
# Faithful macOS (Apple Silicon / aarch64-apple-darwin) build of Stash desktop.
# GPL-3.0-or-later. No behavior changes vs the Windows build; only packaging differs.
# Requires: Rust stable >=1.85, Node, Xcode Command Line Tools, Homebrew; `brew install rust node mpv dylibbundler`.
# Produces a SELF-CONTAINED .app: bundles libmpv.2.dylib + transitive deps, @loader_path, ad-hoc re-signs.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

command -v cargo >/dev/null || { echo "Rust not found. Install: brew install rust  (or https://rustup.rs)"; exit 1; }
command -v npm   >/dev/null || { echo "Node not found. Install: brew install node"; exit 1; }
command -v npx   >/dev/null || { echo "npx not found (comes with Node)."; exit 1; }

# libmpv (client API 2.x) is loaded at run time as libmpv.2.dylib.
# Discovery order: $STASH_MPV_LIBRARY -> beside the program -> Homebrew (/opt/homebrew/lib, /opt/homebrew/opt/mpv/lib, /usr/local/lib, /usr/local/opt/mpv/lib).
if [ -z "${STASH_MPV_LIBRARY:-}" ]; then
  if command -v brew >/dev/null && [ -f "$(brew --prefix mpv 2>/dev/null)/lib/libmpv.2.dylib" ]; then
    echo "Using Homebrew libmpv.2.dylib (also auto-detected at launch)."
  else
    echo "NOTE: libmpv not found. Install: brew install mpv  (or set STASH_MPV_LIBRARY to a libmpv.2.dylib)."
  fi
fi

# Stash Account + sync, matching the Windows release build. (account::built_on() also honors runtime STASH_ACCOUNTS=1.)
export STASH_ACCOUNTS="${STASH_ACCOUNTS:-1}"

echo "== Build UI (SvelteKit -> apps/desktop/ui/dist) =="
( cd "$ROOT/apps/desktop/ui" && npm install && npm run build )

# No PII in artifacts: strip build-machine paths from the binary.
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$ROOT=. --remap-path-prefix=${HOME}=/home/user --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo"

echo "== Tauri macOS bundle: .app + .dmg (ad-hoc signed) =="
( cd "$ROOT/apps/desktop/src-tauri" && npx @tauri-apps/cli@2 build )

# ---- Self-contained macOS: bundle libmpv.2.dylib + its transitive dylibs, rewrite to @loader_path, re-sign ad-hoc.
APP="$ROOT/target/release/bundle/macos/Stash.app"
MPV_LIB="${STASH_MPV_LIBRARY:-$(brew --prefix mpv 2>/dev/null)/lib/libmpv.2.dylib}"
# A Stash.app without its own libmpv plays nothing on a Mac without Homebrew's mpv: that is a failed build, not a warning.
[ -f "$MPV_LIB" ] || { echo "libmpv.2.dylib not found for bundling: brew install mpv, or set STASH_MPV_LIBRARY"; exit 1; }
command -v dylibbundler >/dev/null || { echo "dylibbundler not found: brew install dylibbundler"; exit 1; }
{
  mkdir -p "$APP/Contents/Frameworks"
  cp -L "$MPV_LIB" "$APP/Contents/MacOS/libmpv.2.dylib"
  dylibbundler -b -x "$APP/Contents/MacOS/libmpv.2.dylib" -d "$APP/Contents/Frameworks" -p "@loader_path/../Frameworks" -cd -of -ns
  install_name_tool -id @loader_path/libmpv.2.dylib "$APP/Contents/MacOS/libmpv.2.dylib"
  # dylibbundler can add @loader_path/../Frameworks twice; dyld rejects duplicate LC_RPATH. Remove extra copies (loop until one remains).
  while [ "$(otool -l "$APP/Contents/MacOS/libmpv.2.dylib" | grep -c '@loader_path/../Frameworks')" -gt 1 ]; do
    install_name_tool -delete_rpath "@loader_path/../Frameworks/" "$APP/Contents/MacOS/libmpv.2.dylib" 2>/dev/null \
      || install_name_tool -delete_rpath "@loader_path/../Frameworks" "$APP/Contents/MacOS/libmpv.2.dylib" 2>/dev/null || break
  done
  # Homebrew's libraries need the macOS they were built for, or a newer one. The app says so, and an older Mac then refuses to open
  # it with that reason, instead of opening a Stash without sound.
  NEEDS="$(for lib in "$APP/Contents/MacOS/"* "$APP/Contents/Frameworks/"*.dylib; do otool -l "$lib"; done | awk '$1 == "minos" { print $2 }' | sort -V | tail -1)"
  plutil -replace LSMinimumSystemVersion -string "$NEEDS" "$APP/Contents/Info.plist"
  codesign --force --deep --sign - "$APP"
  echo "Bundled libmpv.2.dylib + deps; ad-hoc signed; needs macOS $NEEDS or newer."
}

# Tauri made its .dmg before libmpv went into the .app: made again from the finished .app, with the Applications shortcut.
DMG_DIR="$ROOT/target/release/bundle/dmg"
VERSION="$(sed -n 's/^ *"version": *"\([^"]*\)".*/\1/p' "$ROOT/apps/desktop/src-tauri/tauri.conf.json" | head -1)"
DMG="$DMG_DIR/Stash_${VERSION}_$(uname -m | sed 's/arm64/aarch64/').dmg"
STAGE="$(mktemp -d)"
cp -R "$APP" "$STAGE/"
ln -s /Applications "$STAGE/Applications"
mkdir -p "$DMG_DIR"
rm -f "$DMG_DIR"/*.dmg
hdiutil create -volname Stash -srcfolder "$STAGE" -ov -format UDZO "$DMG"
rm -rf "$STAGE"

echo "Built:"
echo "  $ROOT/target/release/bundle/macos/Stash.app"
echo "  $ROOT/target/release/bundle/dmg/Stash_*_aarch64.dmg"
echo
echo "Self-contained .app: libmpv.2.dylib + transitive deps bundled (no brew mpv needed at run time); STASH_MPV_LIBRARY overrides."
echo "Local run on this machine needs no Gatekeeper step. For distribution to other Macs, sign with a Developer ID"
echo "  and notarize via APPLE_ID / APPLE_PASSWORD / APPLE_TEAM_ID (or APPLE_API_KEY*); then Gatekeeper accepts it."
