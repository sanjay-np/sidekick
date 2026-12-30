#!/usr/bin/env python3
"""Build the character folder from rendered clips: python3 tools/avatar/pack.py work/render assets/unity-chan"""
import json
import shutil
import sys
from pathlib import Path

from PIL import Image

ROOT = Path(__file__).resolve().parents[2]
# All of them: another character may lack some, she may not.
CLIPS = ("idle walk sit sleep happy held fall land blink look wake wave annoyed "
         "headphones listen dance sulk sitdown sitblink sitlook sitsway sitpat sitthink stretch yawn preen pat think "
         "dizzy turn rock sneeze trip cheer slump nightwave nod talk sittalk hark sithark sitread sittea sitlaptop").split()
LICENCE = {
    "docs/EN_Unity-Chan License Terms and Condition_UCL3.0.pdf": "UCL3.0_EN.pdf",
    "docs/JP_Unity-Chan License Terms and Condition_UCL3.0.pdf": "UCL3.0_JP.pdf",
    "logo/UnityChanLicenseLogo/png/Light_Frame.png": "Light_Frame.png",
    "logo/UnityChanLicenseLogo/png/Light_Silhouette.png": "Light_Silhouette.png",
    "logo/UnityChanLicenseLogo/png/Dark_Silhouette.png": "Dark_Silhouette.png",
}
README = """\
© Unity Technologies Japan/UCL

These pictures show Unity-chan and are derivative works of the official "SD Unity-chan 3D Model Data" by
Unity Technologies Japan. They are used and shared under the Unity-chan License Terms 3.0 (UCL 3.0),
which are in this folder in English and Japanese; the Japanese text is the binding one. If you pass these
pictures on, the same licence goes with them: keep this folder and the line above.

This is a fan-made work. It is not made, sold or endorsed by Unity Technologies Japan.

Unity-chan, these pictures included, must not be used as training data or input data for AI image
generation (Article 3, 2 (7) of the licence).

Model: https://unity3d.jp/unity-chan_contents/download.php?id=SDUnityChan&v=3.1
Licence: https://unity3d.jp/unity-chan_contents/license.php?lang=en
"""


def main():
    source, out = Path(sys.argv[1]), Path(sys.argv[2])
    missing = [n for n in CLIPS if not all((source / f"{n}.{end}").exists() for end in ("json", "png"))]
    if missing:
        sys.exit(f"{source} lacks {', '.join(missing)}: render them first. Nothing was written.")
    out.mkdir(parents=True, exist_ok=True)
    pack = {
        "format": 1, "name": "Unity-chan", "credit": "© Unity Technologies Japan/UCL",
        "license": "Unity-chan License 3.0", "height": 320, "faces": "right", "clips": {},
    }
    for name in CLIPS:
        entry = json.loads((source / f"{name}.json").read_text())
        pack["clips"][name] = entry
        image = Image.open(source / entry["sheet"])
        assert image.mode == "RGBA"
        # Colour under full transparency is never seen: clearing it changes nothing and saves space.
        clear = Image.new("RGBA", image.size)
        clear.paste(image, mask=image.getchannel("A").point(lambda a: 255 if a else 0))
        clear.save(out / entry["sheet"], optimize=True)
    (out / "pack.json").write_text(json.dumps(pack, indent=2, ensure_ascii=False) + "\n")
    licence = out / "License"
    licence.mkdir(exist_ok=True)
    for old, new in LICENCE.items():
        shutil.copyfile(ROOT / "work/licence" / old, licence / new)
        (licence / new).chmod(0o644)
    (licence / "README.txt").write_text(README)
    print(f"{out}: {sum(f.stat().st_size for f in out.rglob('*') if f.is_file()) / 1e6:.1f} MB")


main()
