#!/usr/bin/env bash
# Render the desktop icon at each Windows size and save the 256 px PNG.
set -euo pipefail

icons=$(cd "$(dirname "$0")/../assets/icon" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

for size in 16 24 32 48 64 128 256; do
    rsvg-convert -w "$size" -h "$size" "$icons/ytm.svg" -o "$work/$size.png"
done
# 256 px goes in as PNG, as Windows expects; smaller sizes as bitmaps.
magick "$work"/{16,24,32,48,64,128}.png -define png:format=png32 "$work/256.png" "$icons/ytm.ico"
cp "$work/256.png" "$icons/ytm-256.png"
echo "$icons/ytm.ico"
