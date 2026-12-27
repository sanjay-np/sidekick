# Test desktops

Runs the app on real desktops in Podman containers with virtual screens. Nothing is installed on the
host, and nothing touches the running session.

```sh
cargo build --release
tools/desktops/run.sh build            # once; about 2 GB
tools/desktops/run.sh sway             # one rig
tools/desktops/run.sh all              # all of them, one after the other
tools/desktops/run.sh kwin --pack assets/unity-chan
tools/desktops/run.sh sway --smoke     # tests the rig without the app
tools/desktops/run.sh clean            # removes the image and its base
```

| Rig | Desktop | The app should use |
|---|---|---|
| `sway` | sway, headless, software rendering | layer-shell |
| `labwc` | labwc, headless, software rendering | layer-shell |
| `kwin` | KDE's KWin with a virtual screen | layer-shell |
| `mutter` | GNOME's Mutter with a virtual monitor | X11, through XWayland |
| `x11-openbox` | Xvfb, openbox, picom | X11, blended |
| `x11-plain` | Xvfb, openbox, no compositor | X11, cut to her outline |

Each check prints PASS, FAIL or SKIPPED with what was measured. `work/desktops/RIG/` gets
`result.json`, the screenshots, the app's `--log` output (`app-N.log`) and the desktop's own log.
Check `0` tests the rig before the app: if it fails, the rest is not run.

- The binary comes from the host, so the image is Arch Linux: older systems lack its glibc.
- KWin no longer renders without a GPU, so only that rig gets the GPU's render node
  (`/dev/dri/renderD*`). A render node can draw but not reach a screen.
- Everything runs under `tools/heavy.sh`, one container at a time.
- `rig/start.sh` starts the desktop, `rig/devices.py` has a pointer and a camera for each,
  `rig/window.py` is the window below her, `rig/player.py` a pretended media player, `rig/checks.py`
  holds the checks.
