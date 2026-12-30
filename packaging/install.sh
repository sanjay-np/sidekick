#!/bin/sh
# Installs Sidekick for you alone, or updates her: ./install.sh
# The README says how to start her at login and how to remove her.
set -eu
cd "$(dirname "$0")"
bin="$HOME/.local/bin"
data="${XDG_DATA_HOME:-$HOME/.local/share}"

if ! problem=$(./sidekick --version 2>&1 >/dev/null); then
  echo "She can't run here: $problem" >&2
  echo "She needs libxkbcommon and glibc 2.35 or newer, as in Debian 12, Ubuntu 22.04 or Fedora 36." >&2
  exit 1
fi

mkdir -p "$bin" "$data/sidekick/assets" "$data/applications"
for size in 48 128 256; do
  icons="$data/icons/hicolor/${size}x$size/apps"
  mkdir -p "$icons"
  cp "packaging/icons/sidekick-$size.png" "$icons/sidekick.png"
done
# Under another name first: a program that runs can't be overwritten, but replaced.
cp sidekick "$bin/.sidekick.new"
chmod 755 "$bin/.sidekick.new"
mv -f "$bin/.sidekick.new" "$bin/sidekick"
cp -R assets/unity-chan "$data/sidekick/assets/"
sed "s#^Exec=.*#Exec=\"$bin/sidekick\"#" packaging/sidekick.desktop > "$data/applications/sidekick.desktop"

echo "Installed. Start her from your app menu, or run $bin/sidekick"
echo "If she is running already: $bin/sidekick quit, then start her again."
