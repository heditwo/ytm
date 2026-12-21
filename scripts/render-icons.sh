#!/usr/bin/env bash
# Renders the app icon from assets/icon/*.svg into the files builds use, so builds need no SVG
# tools. Run it after changing an SVG. Needs rsvg-convert and ImageMagick (magick).
#   ytm.ico      Windows executable icon: 16 and 24 px from ytm-small.svg (a simpler drawing
#                that stays readable at that size), 32-128 px from ytm.svg, and 256 px as PNG.
#   ytm-256.png  Linux window icon and desktop entry icon.
set -euo pipefail

icons=$(cd "$(dirname "$0")/../assets/icon" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

for size in 16 24; do
    rsvg-convert -w "$size" -h "$size" "$icons/ytm-small.svg" -o "$work/$size.png"
done
for size in 32 48 64 128 256; do
    rsvg-convert -w "$size" -h "$size" "$icons/ytm.svg" -o "$work/$size.png"
done
# 256 px goes in as PNG, as Windows expects; smaller sizes as bitmaps.
magick "$work"/{16,24,32,48,64,128}.png -define png:format=png32 "$work/256.png" "$icons/ytm.ico"
cp "$work/256.png" "$icons/ytm-256.png"
echo "$icons/ytm.ico"
