#!/usr/bin/env bash
# Run one memory-hungry job at a time, with a memory cap.
#   tools/heavy.sh [-m 4G] COMMAND [ARGS...]
# Everything heavy goes through here: Blender, cargo build/test/clippy, containers.
# Parallel heavy jobs have run this laptop out of memory before.
# Containers live outside this scope: give podman its own --memory as well.
set -euo pipefail
mem=4G
if [[ "${1:-}" == "-m" ]]; then mem="$2"; shift 2; fi
[[ $# -gt 0 ]] || { echo "usage: tools/heavy.sh [-m 4G] COMMAND [ARGS...]" >&2; exit 2; }
lock="${XDG_RUNTIME_DIR:-/tmp}/sidekick-heavy.lock"
exec 9>"$lock"
if ! flock -n 9; then
  echo "heavy.sh: waiting for another heavy job" >&2
  flock -w 540 9 || { echo "heavy.sh: still busy after 9 minutes; try again" >&2; exit 75; }
fi
# The command must not inherit the lock: a daemon it leaves behind would hold it for ever.
systemd-run --user --scope --quiet --collect -p MemoryMax="$mem" -p MemorySwapMax=512M -- "$@" 9>&-
