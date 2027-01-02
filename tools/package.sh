#!/usr/bin/env bash
# Makes the archive of a release in work/package.
#   tools/package.sh          in a Debian 12 container, so that it runs on older systems too
#   tools/package.sh --here   with this computer's own tools: runs only on systems as new as this one
set -euo pipefail
cd "$(dirname "$0")/.."
target=x86_64-unknown-linux-gnu image=docker.io/library/rust:1-slim-bookworm
out=work/package
mkdir -p "$out"

if [[ "${1:-}" != --here ]]; then
  engine=$(command -v podman || command -v docker) || { echo "package.sh: needs podman or docker" >&2; exit 1; }
  # Its own target folder: mixing two systems' builds would compile everything anew each time.
  "$engine" run --rm --memory 4g --security-opt label=disable -v "$PWD:/src" -w /src \
    -e CARGO_TARGET_DIR=/src/work/package/target -e SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-$(date +%s)}" "$image" bash -euc '
      apt-get update -qq
      apt-get install -y -qq --no-install-recommends libxkbcommon-dev pkg-config python3 >/dev/null
      tools/package.sh --here'
  exit
fi

[[ $(uname -m) == x86_64 ]] || { echo "package.sh: only for x86-64 so far" >&2; exit 1; }
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
name=sidekick-$version-x86_64-linux
stage=$(mktemp -d); trap 'rm -rf "$stage"' EXIT
mkdir -p "$stage/$name"/{assets,docs,packaging}
python3 tools/licences.py "$target" > "$stage/$name/THIRD-PARTY-LICENCES.txt"
tools/release.sh
cp "${CARGO_TARGET_DIR:-target}/release/sidekick" packaging/install.sh LICENSE README.md "$stage/$name/"
cp -R assets/unity-chan "$stage/$name/assets/"
cp -R docs/images docs/CONTRACT.md "$stage/$name/docs/"
cp -R packaging/{icons,sidekick.desktop,claude-hooks.json,codex-hooks.json,opencode-sidekick.js} "$stage/$name/packaging/"
"$stage/$name/sidekick" --check "$stage/$name/assets/unity-chan"
chmod -R u=rwX,go=rX "$stage/$name"
tar -C "$stage" --sort=name --owner=0 --group=0 --numeric-owner --mtime="@${SOURCE_DATE_EPOCH:-$(date +%s)}" \
  -cf - "$name" | gzip -n > "$out/$name.tar.gz"
(cd "$out" && sha256sum "$name.tar.gz" > "$name.tar.gz.sha256")
ls -l "$out/$name.tar.gz"
