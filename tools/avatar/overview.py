#!/usr/bin/env python3
"""All clips in one picture: python3 tools/avatar/overview.py assets/unity-chan work/preview

all_clips.webp: every clip playing at 160 px. all_clips.png: six moments of each clip.
"""
import json
import sys
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

folder, out = Path(sys.argv[1]), Path(sys.argv[2])
clips = json.loads((folder / "pack.json").read_text())["clips"]
BACK, INK = "#7f93a8", "#ffffff"
FPS, SECONDS, COLUMNS, TILE = 15, 12, 5, (250, 236)
font = next((ImageFont.truetype(p, 15) for p in (
    "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf", "/usr/share/fonts/noto/NotoSans-Bold.ttf") if Path(p).exists()),
    ImageFont.load_default(15))


def halves(clip):
    sheet = Image.open(folder / clip["sheet"])
    w, h = clip["cell"]
    result = []
    for i in range(clip["frames"]):
        x, y = i % clip["columns"] * w, i // clip["columns"] * h
        cell = Image.new("RGBA", (w, h))
        cell.paste(sheet.crop((x, y, x + w, y + h)))
        result.append(cell.convert("RGBa").resize((w // 2, h // 2), Image.Resampling.BOX).convert("RGBA"))
    return result


pictures = {name: halves(clip) for name, clip in clips.items()}


def tile(name, index, size=TILE, label=True):
    clip, picture = clips[name], pictures[name][index]
    image = Image.new("RGBA", size, BACK)
    draw = ImageDraw.Draw(image)
    floor = size[1] - 14
    draw.line((0, floor, size[0], floor), fill="#6d8197", width=1)
    x = (size[0] - picture.width) // 2
    y = floor - clip["anchor"][1] // 2 if name != "held" else 6
    image.alpha_composite(picture, (x, y))
    if label:
        draw.text((6, 4), name, fill=INK, font=font, stroke_width=2, stroke_fill="#3a4a5c")
    return image


rows = -(-len(clips) // COLUMNS)
movie = []
for step in range(FPS * SECONDS):
    frame = Image.new("RGB", (TILE[0] * COLUMNS, TILE[1] * rows), BACK)
    for i, (name, clip) in enumerate(clips.items()):
        now = step / FPS
        if clip["loop"]:
            index = int(now * clip["fps"] + 1e-6) % clip["frames"]
        else:  # play once, then rest a moment on the last frame
            length = clip["frames"] / clip["fps"]
            index = min(int(now % (SECONDS / round(SECONDS / (length + 0.6))) * clip["fps"] + 1e-6), clip["frames"] - 1)
        frame.paste(tile(name, index).convert("RGB"), (i % COLUMNS * TILE[0], i // COLUMNS * TILE[1]))
    movie.append(frame)
movie[0].save(out / "all_clips.webp", save_all=True, append_images=movie[1:], duration=round(1000 / FPS), loop=0,
              quality=88, method=4)

SHOWN = 6
poses = Image.new("RGB", (TILE[0] * SHOWN, TILE[1] * len(clips)), BACK)
for row, (name, clip) in enumerate(clips.items()):
    last = clip["frames"] if clip["loop"] else clip["frames"] - 1
    for column in range(SHOWN):
        index = int(column * last / (SHOWN if clip["loop"] else SHOWN - 1))
        poses.paste(tile(name, index, label=column == 0).convert("RGB"), (column * TILE[0], row * TILE[1]))
poses.save(out / "all_clips.png", optimize=True)
