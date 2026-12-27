#!/usr/bin/env bash
# Build target/release/sidekick without this computer's folder names inside it.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo_home="${CARGO_HOME:-$HOME/.cargo}"
# Later rules win, so the widest one comes first.
export RUSTFLAGS="--remap-path-prefix=$HOME=/home --remap-path-prefix=$cargo_home=/cargo --remap-path-prefix=$PWD=/sidekick"
cargo build --release --locked "$@"
if grep -aqF "$HOME/" target/release/sidekick; then
  echo "release.sh: the binary still contains $HOME" >&2; exit 1
fi
echo "target/release/sidekick is ready"
