#!/usr/bin/env bash
# Makes the pictures of the README in docs/images, from her sheets and from scenes the app draws itself.
#   tools/readme_pictures.sh
# Needs ImageMagick 7 with WebP, and python3.
set -euo pipefail
cd "$(dirname "$0")/.."
pack=assets/unity-chan out=docs/images
tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
mkdir -p "$out"

# Bubble, menu and chat: the dark half of the previews, without the empty space above.
tools/heavy.sh cargo test --quiet overlay::tests::previews -- --ignored
scene() { # NAME PREVIEW HEIGHT
  magick "work/preview-out/$2@1.5.png" -gravity East -crop 50%x100%+0+0 +repage \
    -gravity South -crop "x$3+0+0" +repage -strip "$out/$1.png"
}
scene bubble heading 450; scene menu menu 330; scene settings menu-settings 330; scene chat voice-speaking 600

# cut CLIP: all its frames, 400 x 420, standing on the same spot in all of them.
cut() {
  local sheet w h left top
  read -r sheet w h left top < <(python3 -I - "$pack/pack.json" "$1" <<'PY'
import json, sys
clip = json.load(open(sys.argv[1]))["clips"][sys.argv[2]]
(w, h), (x, y) = clip["cell"], clip["anchor"]
floor = 60 if sys.argv[2] == "held" else 404
print(clip["sheet"], w, h, x - 200, y - floor)
PY
  )
  magick "$pack/$sheet" -crop "${w}x$h" +repage -background none \
    -extent "400x420$(printf '%+d%+d' "$left" "$top")" "$tmp/$1-%03d.png"
}

# Three at a time: every sheet needs some hundred megabytes.
clips=(dance happy headphones wave held sitread sittea sitlaptop annoyed sleep)
running=()
for clip in "${clips[@]}"; do
  cut "$clip" & running+=($!)
  if ((${#running[@]} == 3)); then for job in "${running[@]}"; do wait "$job"; done; running=(); fi
done
for job in "${running[@]}"; do wait "$job"; done

# A row of things she does.
magick "$tmp"/{happy-009,held-006,dance-020,sitread-030,sittea-030,sitlaptop-030,annoyed-016,sleep-010}.png \
  +append -resize 50% -strip -define webp:alpha-quality=95 -quality 90 "$out/poses.webp"

# She waves, hops, puts her headphones on, dances and takes them off again.
magick -delay 8 -dispose Background "$tmp"/wave-{000..029}.png "$tmp"/happy-{000..019}.png \
  "$tmp"/headphones-{000..017}.png "$tmp"/dance-{000..055}.png "$tmp"/headphones-{017..000}.png \
  -resize 75% -strip -loop 0 -define webp:method=4 -quality 80 "$out/hello.webp"
ls -l "$out"
