#!/usr/bin/env python3
"""Draw the placeholder character (assets/placeholder): a plain blob for tests and development."""
import json, math
from pathlib import Path
from PIL import Image, ImageDraw

OUT = Path(__file__).resolve().parent.parent / "assets" / "placeholder"
W = H = 384
CX, FLOOR = 192, 368
CLIPS = {  # name: (frames, fps, loops)
    "idle": (8, 8, True), "walk": (8, 12, True), "sit": (8, 6, True), "sleep": (8, 4, True),
    "happy": (8, 12, False), "held": (8, 8, True), "fall": (2, 8, True), "land": (6, 12, False),
    "blink": (4, 12, False), "look": (8, 6, False), "wake": (6, 8, False), "wave": (10, 10, False),
    "annoyed": (8, 10, False), "headphones": (8, 12, False), "listen": (12, 12, True), "dance": (12, 12, True),
}
BODY, DARK, SHOE, BLUSH, CUPS = (214, 60, 160, 255), (60, 20, 50, 255), (90, 40, 110, 255), (255, 150, 190, 255), (70, 120, 220, 255)

def frame(name, i, n):
    im = Image.new("RGBA", (W, H), (0, 0, 0, 0)); d = ImageDraw.Draw(im)
    s = math.sin(2 * math.pi * i / n)
    top, wide, dx, floor, step = FLOOR - 320, 100, 0, FLOOR, 0
    if name in ("idle", "blink", "look"): top += 3 + 3 * s
    if name == "walk": step, top = 26 * s, top + 4 + 4 * abs(s)
    if name == "sit": top += 90 + 2 * s; wide = 112
    if name == "sleep": top += 170 + 4 * s; wide = 135
    if name == "happy": top += 4; floor -= 18 * abs(math.sin(2 * math.pi * i / n)); top -= 0
    if name == "held": dx = 10 * s
    if name == "land": top += 80 * (1 - i / (n - 1)); wide = 100 + 25 * (1 - i / (n - 1))
    if name == "wake": top += 170 * (1 - i / (n - 1))
    if name == "annoyed": dx = 6 * (-1) ** i
    if name in ("headphones", "listen", "dance"): top += 3
    if name == "listen": top += 3 - 3 * math.cos(2 * math.pi * i / n)
    if name == "dance": dx, step = 24 * s, 16 * s; top += 12 * abs(s)
    cx = CX + dx
    d.ellipse((cx - 62 + step, floor - 30, cx - 6 + step, floor), fill=SHOE)
    d.ellipse((cx + 6 - step, floor - 30, cx + 62 - step, floor), fill=SHOE)
    d.rounded_rectangle((cx - wide, top, cx + wide, floor - 14), radius=80, fill=BODY, outline=DARK, width=6)
    if name == "wave": d.line((cx + wide - 10, top + 170, cx + wide + 45, top + 90 + 25 * s), fill=DARK, width=20)
    eye, look = top + 78, 14 * s if name == "look" else 14
    for ex in (cx - 32 + look, cx + 40 + look):
        if name in ("sleep", "happy", "listen", "dance") or (name == "headphones" and i > n // 2) or (name == "blink" and i in (1, 2)):
            d.arc((ex - 14, eye - 8, ex + 14, eye + 14), 180, 360, fill=DARK, width=6)
        else: d.ellipse((ex - 11, eye - 16, ex + 11, eye + 16), fill=DARK)
        if name == "annoyed": d.line((ex - 16, eye - 28, ex + 16, eye - 22), fill=DARK, width=6)
        d.ellipse((ex - 14, eye + 24, ex + 14, eye + 36), fill=BLUSH)
    if name in ("listen", "dance") or (name == "headphones" and i):  # they come down from above
        y = top + 60 - (16 * (1 - i / (n - 1)) if name == "headphones" else 0)
        d.arc((cx - wide - 6, y - 72, cx + wide + 6, y + 90), 180, 360, fill=CUPS, width=14)
        for side in (-1, 1): d.ellipse((cx + side * wide - 20, y - 14, cx + side * wide + 20, y + 54), fill=CUPS, outline=DARK, width=5)
    return im, (round(cx - 90), round(top), 180, 130)

def main():
    OUT.mkdir(parents=True, exist_ok=True)
    clips = {}
    for name, (n, fps, loop) in CLIPS.items():
        cols = min(4, n); sheet = Image.new("RGBA", (cols * W, math.ceil(n / cols) * H), (0, 0, 0, 0))
        for i in range(n):
            im, head = frame(name, i, n)
            x0, y0, x1, y1 = im.getbbox(); assert x0 > 0 and y0 > 0 and x1 < W and y1 < H, (name, i, im.getbbox())
            sheet.paste(im, (i % cols * W, i // cols * H))
            if i == n - 1: last = head
        sheet.save(OUT / f"{name}.png", optimize=True)
        clips[name] = dict(sheet=f"{name}.png", cell=[W, H], columns=cols, frames=n, fps=fps, loop=loop,
                           anchor=[CX, 70] if name == "held" else [CX, FLOOR], head=list(last))
    clips["walk"]["stride"] = 104
    pack = dict(format=1, name="Placeholder", credit="Placeholder drawing made for Sidekick", license="MIT",
                height=320, faces="right", clips=clips)
    (OUT / "pack.json").write_text(json.dumps(pack, indent=2) + "\n")
main()
