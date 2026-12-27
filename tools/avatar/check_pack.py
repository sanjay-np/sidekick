#!/usr/bin/env python3
"""Check the art of a character folder: python3 tools/avatar/check_pack.py assets/unity-chan

Looks at what `sidekick --check` can't judge: empty frames, pixels on cell edges, one floor line,
seamless loops, one-shot clips that start and end on the idle pose, and that the music clips join up.
"""
import json
import sys
from pathlib import Path

import numpy as np
from PIL import Image

FLOOR = ["idle", "blink", "look", "walk", "sit", "sleep", "wake", "wave", "happy", "annoyed", "land",
         "headphones", "listen", "dance", "sulk"]
STANDING = [n for n in FLOOR if n not in ("sit", "sleep", "sulk")]
TO_IDLE = ["blink", "look", "wave", "happy", "annoyed", "wake", "land"]
FROM_IDLE = ["blink", "look", "wave", "happy", "annoyed", "headphones"]
FLOOR_SLACK = 8  # px at full size a sitting or lying figure may dip below the floor line (hair, cloth)
SPAN = 700       # px of a shared canvas around the anchor, to compare clips with different cells

folder = Path(sys.argv[1])
pack = json.loads((folder / "pack.json").read_text())
problems = []


def frames(clip):
    sheet = Image.open(folder / clip["sheet"])
    if sheet.mode != "RGBA":
        problems.append(f"{clip['sheet']}: {sheet.mode}, not RGBA")
        sheet = sheet.convert("RGBA")
    w, h = clip["cell"]
    rows = -(-clip["frames"] // clip["columns"])
    if sheet.size != (w * clip["columns"], h * rows):
        problems.append(f"{clip['sheet']}: size {sheet.size}, pack.json says {(w * clip['columns'], h * rows)}")
    sheet = np.asarray(sheet)
    return [sheet[i // clip["columns"] * h:, i % clip["columns"] * w:][:h, :w] for i in range(clip["frames"])]


def placed(frame, anchor):
    """Premultiplied, on a canvas where the anchor is always in the same spot."""
    canvas = np.zeros((SPAN * 2, SPAN * 2, 4))
    h, w = frame.shape[:2]
    alpha = frame[..., 3:] / 255
    x, y = SPAN - anchor[0], SPAN - anchor[1]
    canvas[y:y + h, x:x + w] = np.concatenate([frame[..., :3] * alpha, frame[..., 3:]], axis=2)
    return canvas


def difference(a, b):
    """Mean change over the pixels either picture covers, 0 to 255."""
    covered = (a[..., 3] > 0) | (b[..., 3] > 0)
    return float(np.abs(a - b)[covered].mean())


idle = None
print(f"{'clip':9}{'frames':>7}{'seconds':>9}{'margin':>8}{'below':>7}{'normal step':>13}{'seam':>7}{'start':>7}{'end':>7}")
for name in ["idle"] + [n for n in pack["clips"] if n != "idle"]:
    clip = pack["clips"][name]
    pictures = frames(clip)
    ax, ay = clip["anchor"]
    margins, below = [], []
    for i, picture in enumerate(pictures):
        ys, xs = np.nonzero(picture[..., 3])
        if len(ys) < 1000:
            problems.append(f"{name} {i}: empty or nearly empty")
            continue
        h, w = picture.shape[:2]
        margins.append(min(xs.min(), ys.min(), w - 1 - xs.max(), h - 1 - ys.max()))
        solid = np.nonzero((picture[..., 3] > 127).any(axis=1))[0]
        below.append(int(solid.max()) + 1 - ay)
    if min(margins) < 1:
        problems.append(f"{name}: a pixel touches the cell edge")
    canvases = [placed(p, clip["anchor"]) for p in pictures]
    idle = canvases[0] if idle is None else idle
    steps = [difference(a, b) for a, b in zip(canvases, canvases[1:])]
    seam = difference(canvases[-1], canvases[0]) if clip["loop"] else None
    start, end = difference(idle, canvases[0]), difference(canvases[-1], idle)
    print(f"{name:9}{len(pictures):7}{len(pictures) / clip['fps']:9.2f}{min(margins):8}{max(below):7}"
          f"{np.median(steps):7.1f}/{max(steps):5.1f}{'' if seam is None else format(seam, '.1f'):>7}{start:7.1f}{end:7.1f}")
    if name in STANDING and not -4 <= below[0 if name != "wake" else -1] <= 3:
        problems.append(f"{name}: she stands {below[0]} px off the floor line")
    if name in FLOOR and max(below) > (4 if name in STANDING and name != "wake" else FLOOR_SLACK):
        problems.append(f"{name}: reaches {max(below)} px below the floor line")
    if name in ("sit", "sleep", "sulk") and max(below) < -4:
        problems.append(f"{name}: floats {-max(below)} px above the floor")
    if seam is not None and seam > max(steps) * 1.1 + 0.3:
        problems.append(f"{name}: the loop jumps ({seam:.1f}, normal steps up to {max(steps):.1f})")
    if name in FROM_IDLE and start > 1:
        problems.append(f"{name}: starts away from the idle pose ({start:.1f})")
    if name in TO_IDLE and end > max(steps) * 1.1 + 0.3:
        problems.append(f"{name}: ends away from the idle pose ({end:.1f}, normal steps up to {max(steps):.1f})")
if "sleep" in pack["clips"] and "wake" in pack["clips"]:
    sleep, wake = pack["clips"]["sleep"], pack["clips"]["wake"]
    jump = difference(placed(frames(sleep)[0], sleep["anchor"]), placed(frames(wake)[0], wake["anchor"]))
    print(f"sleep to wake: {jump:.1f}")
    if jump > 6:
        problems.append(f"wake starts away from the sleep pose ({jump:.1f})")
if "listen" in pack["clips"]:
    def ends(name):
        """Its first picture, its last, and the largest step between two of its pictures."""
        clip = pack["clips"][name]
        canvases = [placed(p, clip["anchor"]) for p in frames(clip)]
        return canvases[0], canvases[-1], max(difference(a, b) for a, b in zip(canvases, canvases[1:]))
    first, last, step = ends("listen")
    for name in ("headphones", "dance"):
        if name not in pack["clips"]:
            continue
        begin, end, own = ends(name)
        jump = difference(end, first)
        print(f"{name} to listen: {jump:.1f}")
        if jump > max(own, step) * 1.1 + 0.3:
            problems.append(f"{name}: its end doesn't join up with listen ({jump:.1f})")
        if name == "dance":
            jump = difference(begin, first)
            print(f"dance and listen, first pictures: {jump:.1f}")
            if jump > 6:
                problems.append(f"dance starts away from listen's first picture ({jump:.1f})")
for problem in problems:
    print("PROBLEM", problem)
print("OK" if not problems else f"{len(problems)} problems")
sys.exit(bool(problems))
