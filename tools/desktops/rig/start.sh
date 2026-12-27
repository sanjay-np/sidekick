#!/usr/bin/env bash
# Inside the container: start the desktop named in $RIG, then the checks in it.
set -uo pipefail
ulimit -c 0
here=/repo/tools/desktops/rig
if [[ -z "${DBUS_SESSION_BUS_ADDRESS:-}" ]]; then
  export XDG_RUNTIME_DIR=/tmp/run HOME=/tmp/home
  mkdir -p -m 700 "$XDG_RUNTIME_DIR" "$HOME" /tmp/.X11-unix
  exec dbus-run-session -- "$0"
fi
export LIBGL_ALWAYS_SOFTWARE=1 GSK_RENDERER=cairo NO_AT_BRIDGE=1 GTK_A11Y=none
export WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1
# Three layouts for the keyboard checks: Latin, Nepali, and one with dead keys.
export XKB_DEFAULT_LAYOUT=us,np,de XKB_DEFAULT_OPTIONS=compose:menu,grp:sclk_toggle
checks=(python3 "$here/checks.py")
log=/out/desktop.log

case "$RIG" in
  sway)
    cp "$here/sway.conf" /tmp/sway.conf
    sway -c /tmp/sway.conf >"$log" 2>&1 & desktop=$! ;;
  labwc)
    mkdir -p /tmp/labwc && cp "$here"/labwc/* /tmp/labwc/
    labwc -C /tmp/labwc -s "$here/session.sh" >"$log" 2>&1 & desktop=$! ;;
  kwin)
    # No title bar over the test window.
    mkdir -p "$HOME/.config"
    printf '[Windows]\nBorderlessMaximizedWindows=true\n' >"$HOME/.config/kwinrc"
    printf '[Layout]\nUse=true\nLayoutList=us,np,de\nVariantList=,,\nResetOldOptions=true\nOptions=%s\n' "$XKB_DEFAULT_OPTIONS" >"$HOME/.config/kxkbrc"
    # These two switches only open KWin's own test interfaces to the scripts here.
    export KWIN_WAYLAND_NO_PERMISSION_CHECKS=1 KWIN_SCREENSHOT_NO_PERMISSION_CHECKS=1
    kwin_wayland --virtual --width 1280 --height 720 --xwayland --no-lockscreen \
      --no-global-shortcuts "$here/session.sh" >"$log" 2>&1 & desktop=$! ;;
  mutter)
    pipewire >/out/pipewire.log 2>&1 &
    sleep 0.5
    wireplumber >/out/wireplumber.log 2>&1 &
    python3 "$here/locale1.py" &
    sleep 0.5
    DBUS_SYSTEM_BUS_ADDRESS="$DBUS_SESSION_BUS_ADDRESS" mutter --headless --wayland --virtual-monitor 1280x720 -- "$here/session.sh" >"$log" 2>&1 & desktop=$! ;;
  x11-*)
    Xvfb :7 -screen 0 1280x1024x24 -nolisten tcp -noreset >"$log" 2>&1 & desktop=$!
    export DISPLAY=:7
    for _ in {1..50}; do xprop -root >/dev/null 2>&1 && break; sleep 0.1; done
    setxkbmap -layout "$XKB_DEFAULT_LAYOUT" -option "$XKB_DEFAULT_OPTIONS"
    openbox >>"$log" 2>&1 &
    [[ $RIG == x11-openbox ]] && picom --backend xrender >>"$log" 2>&1 &
    "$here/session.sh" ;;
esac

# session.sh, started by the desktop itself, leaves its environment here.
for _ in {1..150}; do
  [[ -s /tmp/session.env ]] && break
  kill -0 "$desktop" 2>/dev/null || { echo "$RIG did not start:"; tail -20 "$log"; exit 1; }
  sleep 0.1
done
[[ -s /tmp/session.env ]] || { echo "$RIG started no session:"; tail -20 "$log"; exit 1; }
set -a; . /tmp/session.env; set +a
"${checks[@]}"
status=$?
kill "$desktop" 2>/dev/null
exit $status
