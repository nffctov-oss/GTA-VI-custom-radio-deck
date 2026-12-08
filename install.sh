#!/usr/bin/env bash
set -euo pipefail
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
DLL_SRC="$SCRIPT_DIR/target/x86_64-pc-windows-msvc/release/gta6_radio.dll"
LARP_MODS="/home/nffctov/gta6-larp/mods"
RADIO_MOD_DIR="$LARP_MODS/gta6_radio"

if [[ ! -f "$DLL_SRC" ]]; then
  echo "Building gta6_radio.dll..."
  (cd "$SCRIPT_DIR" && cargo xwin build --release --target x86_64-pc-windows-msvc)
fi

mkdir -p "$RADIO_MOD_DIR/mp3"
cp -f "$DLL_SRC" "$LARP_MODS/gta6_radio.dll"
cp -n "$SCRIPT_DIR/assets/stations.conf" "$RADIO_MOD_DIR/stations.conf" 2>/dev/null || true
cp -n "$SCRIPT_DIR/assets/mp3/"*.mp3 "$RADIO_MOD_DIR/mp3/" 2>/dev/null || true

echo "Installed: $LARP_MODS/gta6_radio.dll ($(stat -c%s "$LARP_MODS/gta6_radio.dll") bytes)"
echo "Tracks in $RADIO_MOD_DIR/mp3/: $(ls -1 "$RADIO_MOD_DIR/mp3/" | wc -l)"
