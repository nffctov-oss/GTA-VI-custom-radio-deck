#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
VERSION="1.0.2"
PKG_NAME="GTA6-Vice-Deck-Radio-v${VERSION}"
DIST_DIR="$SCRIPT_DIR/dist"
STAGE_DIR="$DIST_DIR/$PKG_NAME"
ZIP_OUT="$DIST_DIR/${PKG_NAME}.zip"
DLL_SRC="$SCRIPT_DIR/target/x86_64-pc-windows-msvc/release/gta6_radio.dll"

if [[ ! -f "$DLL_SRC" ]]; then
  echo "Building gta6_radio.dll..."
  (cd "$SCRIPT_DIR" && cargo xwin build --release --target x86_64-pc-windows-msvc --lib)
fi

rm -rf "$STAGE_DIR" "$ZIP_OUT"
mkdir -p "$STAGE_DIR/mods/gta6_radio/mp3"

cp -f "$DLL_SRC" "$STAGE_DIR/mods/gta6_radio.dll"
cp -f "$SCRIPT_DIR/assets/stations.conf" "$STAGE_DIR/mods/gta6_radio/stations.conf"
cp -f "$SCRIPT_DIR/assets/mp3/"*.mp3 "$STAGE_DIR/mods/gta6_radio/mp3/"
cp -f "$SCRIPT_DIR/README.md" "$STAGE_DIR/README.md"

(cd "$STAGE_DIR" && 7z a -tzip -mx=5 "$ZIP_OUT" README.md mods >/dev/null)

echo "Packaged PortWatch release:"
echo "  $ZIP_OUT ($(du -h "$ZIP_OUT" | cut -f1))"
echo "Contents:"
7z l "$ZIP_OUT" | grep -E "README|mods/"
