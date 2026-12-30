#!/usr/bin/env bash
# Runs the real voice helper with the real models, but with files for microphone and loudspeaker.
#   tools/voice/try.sh [--long | --language CODE] [target/release/sidekick]
# What she says is played to her, and she has to hear the same words. Prints times and memory.
# --long also waits for the limits of 20 and 60 seconds. --language tries only the model for other
# languages than English, with a sentence in ne, hi, es or de.
#
# Everything runs in a sandbox without network, sound system or home folder. The voice files are
# taken from work/try/data; if they aren't there, they are installed there first, from the folder
# in SIDEKICK_VOICE_ARCHIVES or from the network.
set -euo pipefail
cd "$(dirname "$0")/../.."
what=() language=en
case "${1:-}" in
  --long) what=(--long); shift ;;
  --language) language=$2 what=(--language "$2"); shift 2 ;;
esac
binary=$(realpath "${1:-target/release/sidekick}")
work=$PWD/work/try
mkdir -p "$work/data" "$work/out" "$work/config/sidekick"
# Not the user's own settings.
echo "voice_language = \"$language\"" > "$work/config/sidekick/config.toml"
export XDG_CONFIG_HOME=$work/config
XDG_DATA_HOME=$work/data "$binary" voice status >/dev/null || XDG_DATA_HOME=$work/data "$binary" voice install
exec tools/heavy.sh bwrap --unshare-all --die-with-parent --new-session --clearenv \
  --ro-bind /usr /usr --symlink usr/lib /lib --symlink usr/lib64 /lib64 --symlink usr/bin /bin \
  --ro-bind /etc/ld.so.cache /etc/ld.so.cache --proc /proc --dev /dev --tmpfs /tmp \
  --ro-bind "$binary" /sidekick --ro-bind "$PWD/tools/voice" /tools \
  --ro-bind "$work/data" /data --bind "$work/out" /out --chdir /out \
  --setenv PATH /tools/stand-ins:/usr/bin --setenv XDG_DATA_HOME /data --setenv STAND_INS /out \
  --setenv HOME /nonexistent --setenv LANG C.UTF-8 \
  python3 -Iu /tools/try.py "${what[@]}"
