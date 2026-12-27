#!/usr/bin/env bash
# Run an avatar script in headless Blender, one at a time and with a memory cap.
#   tools/avatar/blender.sh SCRIPT.py [ARGS...]
# e.g. tools/avatar/blender.sh tools/avatar/render.py idle --out work/render
set -euo pipefail
[[ $# -gt 0 ]] || { echo "usage: tools/avatar/blender.sh SCRIPT.py [ARGS...]" >&2; exit 2; }
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
blender="${BLENDER:-$HOME/.local/opt/blender-5.3.1/blender}"
script="$1"; shift
exec "$root/tools/heavy.sh" -m "${BLENDER_MEM:-4G}" "$blender" --background --factory-startup \
  --disable-autoexec --python-exit-code 1 --python "$script" -- "$@"
