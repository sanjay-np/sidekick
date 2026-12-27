#!/usr/bin/env python3
"""Pictures for judging a rendered clip: python3 tools/avatar/preview.py work/render/idle.json OUTDIR

Writes still_320.png, still_160.png, CLIP.webp (160 px tall figure), CLIP.png and sample.png.
"""
import json
import shutil
import sys
from pathlib import Path

import numpy as np
from PIL import Image

entry_path, out = Path(sys.argv[1]), Path(sys.argv[2])
entry = json.loads(entry_path.read_text())
out.mkdir(parents=True, exist_ok=True)
name = entry_path.stem
sheet = Image.open(entry_path.with_name(entry["sheet"]))
w, h = entry["cell"]


def cell(index):
    x, y = index % entry["columns"] * w, index // entry["columns"] * h
    return sheet.crop((x, y, x + w, y + h))


def half(image):
    """Shrink with premultiplied alpha, so no dark or light fringe appears."""
    data = np.asarray(image, np.float64)
    alpha = data[..., 3:] / 255
    data = np.concatenate([data[..., :3] * alpha, alpha * 255], axis=2)
    data = data.reshape(h // 2, 2, w // 2, 2, 4).mean(axis=(1, 3))
    alpha = data[..., 3:] / 255
    data[..., :3] = np.divide(data[..., :3], alpha, out=np.zeros_like(data[..., :3]), where=alpha > 0)
    return Image.fromarray(np.round(data).clip(0, 255).astype(np.uint8), "RGBA")


frames = [half(cell(i)) for i in range(entry["frames"])]
cell(0).save(out / "still_320.png")
frames[0].save(out / "still_160.png")
shutil.copyfile(entry_path.with_name(entry["sheet"]), out / f"{name}.png")
# Whole milliseconds that add up to the exact loop length.
ends = [round((i + 1) * 1000 / entry["fps"]) for i in range(len(frames))]
frames[0].save(out / f"{name}.webp", save_all=True, append_images=frames[1:], lossless=True, exact=False,
               duration=[b - a for a, b in zip([0] + ends, ends)], loop=0, minimize_size=True)

small = frames[0]
gap = 16
panel = small.width + 2 * gap
big = small.resize((small.width * 3, small.height * 3), Image.Resampling.NEAREST)
sample = Image.new("RGBA", (panel * 3 + big.width + 2 * gap, big.height + 2 * gap), "#dfe3ea")
colourful = Image.new("RGBA", (panel, sample.height))
for y in range(sample.height):
    t = y / sample.height
    colourful.paste((int(40 + 200 * t), int(150 - 60 * t), int(190 - 40 * t), 255), (0, y, panel, y + 1))
for i, back in enumerate(("#f6f6f4", "#1c1e26", colourful)):
    sample.paste(back, (i * panel, 0, (i + 1) * panel, sample.height))
    sample.alpha_composite(small, (i * panel + gap, (sample.height - small.height) // 2))
sample.alpha_composite(big, (panel * 3 + gap, gap))
sample.convert("RGB").save(out / "sample.png")
