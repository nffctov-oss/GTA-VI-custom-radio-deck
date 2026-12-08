#!/usr/bin/env bash
set -euo pipefail
LARP_MODS="/home/nffctov/gta6-larp/mods"
rm -f "$LARP_MODS/gta6_radio.dll"
echo "Removed $LARP_MODS/gta6_radio.dll (kept your MP3s in $LARP_MODS/gta6_radio/)"
