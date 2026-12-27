#!/usr/bin/env bash
# Run Sidekick on a real desktop inside a container with a virtual screen.
#   tools/desktops/run.sh RIG|all [--pack DIR] [--bin FILE] [--smoke]
#   tools/desktops/run.sh build | clean
# ONLY=chat_run (or voice_run) in the environment runs only that part of rig/checks.py.
set -euo pipefail
repo="$(cd "$(dirname "$0")/../.." && pwd)"
image=localhost/sidekick-desktops
rigs=(sway labwc kwin mutter x11-openbox x11-plain)
limits=(--memory 2500m --memory-swap 3g --pids-limit 512)

usage() { echo "usage: $0 build|clean|all|RIG [--pack DIR] [--bin FILE] [--smoke]   RIG: ${rigs[*]}" >&2; exit 2; }
[[ $# -gt 0 ]] || usage
what="$1"; shift

# One big job at a time on this machine; the lock is free again between rigs.
heavy() { "$repo/tools/heavy.sh" -m 3G "$@"; }

build() {
  heavy podman build --memory 2500m --memory-swap 3g -t "$image" \
    -f "$repo/tools/desktops/Containerfile" "$repo/tools/desktops"
}

case "$what" in
  build) build; exit ;;
  clean) podman rmi "$image" docker.io/library/archlinux:latest; exit ;;
esac

pack=assets/placeholder bin=target/release/sidekick mode=full
while [[ $# -gt 0 ]]; do
  case "$1" in
    --pack) pack="$2"; shift 2 ;;
    --bin) bin="$2"; shift 2 ;;
    --smoke) mode=smoke; shift ;;
    *) usage ;;
  esac
done
# Paths have to lie inside the repo: nothing else is mounted.
inside() { local p; p="$(realpath -m -- "$1")"; [[ "$p" == "$repo"/* ]] || { echo "$1 is not inside $repo" >&2; exit 2; }; echo "/repo/${p#"$repo"/}"; }
cd "$repo"
pack="$(inside "$pack")"
if [[ $mode == full ]]; then
  [[ -x "$bin" ]] || { echo "$bin does not exist; build it first, or use --smoke" >&2; exit 2; }
fi
bin="$(inside "$bin")"

podman image exists "$image" || build

run_rig() {
  local rig="$1" out="$repo/work/desktops/$1"
  [[ $mode == smoke ]] && out+="-smoke"
  # KWin has no software renderer any more: it needs a GPU's render node, which draws but reaches no screen.
  local device=()
  if [[ $rig == kwin ]]; then
    local node; node="$(compgen -G '/dev/dri/renderD*' | head -1)" || { echo "kwin: SKIPPED, KWin needs /dev/dri/renderD*" >&2; return 1; }
    device=(--device "$node")
  fi
  rm -rf "$out"; mkdir -p "$out"
  heavy podman run --rm --name "sidekick-rig-$rig" --network none --userns keep-id \
    --cap-drop all --security-opt no-new-privileges "${limits[@]}" --shm-size 256m --tmpfs /small:size=4m,mode=1777 "${device[@]}" \
    -v "$repo:/repo:ro" -v "$out:/out" \
    -e RIG="$rig" -e PACK="$pack" -e BIN="$bin" -e MODE="$mode" -e ONLY="${ONLY:-}" \
    "$image" timeout -k 5 540 /repo/tools/desktops/rig/start.sh
}

if [[ $what == all ]]; then
  status=0
  for rig in "${rigs[@]}"; do run_rig "$rig" || status=1; done
  exit $status
fi
[[ " ${rigs[*]} " == *" $what "* ]] || usage
run_rig "$what"
