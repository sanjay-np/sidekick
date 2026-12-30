#!/usr/bin/env bash
# Makes her icon in packaging/icons from the first picture of her idle sheet, by our own drawing of a
# plain round background. It shows Unity-chan: © Unity Technologies Japan/UCL, see assets/unity-chan/License.
# Needs ImageMagick 7.
set -euo pipefail
cd "$(dirname "$0")/.."
out=packaging/icons
mkdir -p "$out"
tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
# Her head and shoulders, 208 pixels square, a little larger than the circle at the top: her hair sticks out.
magick assets/unity-chan/idle.png -crop 280x392+0+0 +repage -background none \
  -crop 208x208+78+16 +repage -resize 480x480 "$tmp/her.png"
magick -size 512x512 xc:none -fill '#ffd9e6' -stroke '#be3e68' -strokewidth 14 \
  -draw 'circle 256,264 256,30' "$tmp/back.png"
# Below the middle she ends at the circle.
magick -size 512x512 xc:none -fill white -draw 'circle 256,264 256,36' -draw 'rectangle 0,0 511,264' "$tmp/mask.png"
magick -size 512x512 xc:none "$tmp/her.png" -gravity South -geometry +0+14 -composite \
  "$tmp/mask.png" -compose DstIn -composite "$tmp/cut.png"
magick "$tmp/back.png" "$tmp/cut.png" -compose Over -composite "$tmp/icon.png"
for size in 48 128 256; do
  magick "$tmp/icon.png" -filter Lanczos -resize "${size}x$size" -strip "$out/sidekick-$size.png"
done
ls -l "$out"
