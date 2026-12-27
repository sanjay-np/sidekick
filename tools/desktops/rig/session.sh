#!/usr/bin/env bash
# Started by the desktop, as a user's session would be: hands the display names to start.sh.
{ echo "WAYLAND_DISPLAY=${WAYLAND_DISPLAY:-}"; echo "DISPLAY=${DISPLAY:-}"; [[ -z "${XAUTHORITY:-}" ]] || echo "XAUTHORITY=$XAUTHORITY"; } >/tmp/session.tmp
mv /tmp/session.tmp /tmp/session.env
[[ $RIG == x11-* || $RIG == sway || $RIG == labwc ]] || exec sleep infinity
