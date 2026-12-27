#!/usr/bin/env -S python3 -I
"""Rebuild the real file tree of a .unitypackage (untrusted input).

    python3 -I tools/avatar/unpack.py PACKAGE OUTDIR

A .unitypackage is a gzipped tar of GUID folders, each with `pathname`, `asset` and
`asset.meta`. Nothing from the package is run. OUTDIR must be missing or empty.
"""
import re
import shutil
import sys
import tarfile
from pathlib import Path, PurePosixPath

MAX_FILE = 256 << 20
MAX_TOTAL = 2 << 30
KINDS = {
    "FBX": {".fbx"},
    "Textures": {".png", ".tga", ".psd", ".jpg", ".jpeg", ".tif", ".tiff", ".bmp", ".exr"},
    "Unity animation clips": {".anim"},
    "Materials": {".mat"},
}


def safe_path(raw: bytes) -> PurePosixPath:
    # Unity writes "Assets/...", sometimes followed by a newline and "00".
    text = raw.split(b"\n", 1)[0].decode("utf-8").rstrip("\r")
    if not text or "\\" in text or ":" in text or any(ord(c) < 32 for c in text):
        raise ValueError(f"bad pathname {text!r}")
    path = PurePosixPath(text)
    if path.is_absolute() or ".." in path.parts or path.parts[0] != "Assets":
        raise ValueError(f"refused pathname {text!r}")
    return path


def main() -> None:
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    package, out = Path(sys.argv[1]), Path(sys.argv[2])
    if out.exists() and any(out.iterdir()):
        sys.exit(f"{out} is not empty")
    out.mkdir(parents=True, exist_ok=True)

    entries: dict[str, dict[str, tarfile.TarInfo]] = {}
    total = 0
    found = []
    with tarfile.open(package, "r:gz") as tar:
        for info in tar:
            if info.isdir():
                continue
            if not info.isreg():
                sys.exit(f"refused: {info.name!r} is a link or device")
            match = re.fullmatch(r"(?:\./)?([0-9a-f]{32})/(pathname|asset|asset\.meta|preview\.png)", info.name)
            if not match:
                if info.name.lstrip("./") in {".icon.png", "icon.png"}:
                    continue
                sys.exit(f"refused: unexpected entry {info.name!r}")
            total += info.size
            if info.size > MAX_FILE or total > MAX_TOTAL:
                sys.exit("refused: package too large")
            entries.setdefault(match[1], {})[match[2]] = info

        def copy(info: tarfile.TarInfo, target: Path) -> None:
            target.parent.mkdir(parents=True, exist_ok=True)
            with tar.extractfile(info) as src, open(target, "xb") as dst:  # x: never overwrite
                shutil.copyfileobj(src, dst)

        for guid, parts in sorted(entries.items()):
            if "pathname" not in parts:
                sys.exit(f"refused: {guid} has no pathname")
            path = safe_path(tar.extractfile(parts["pathname"]).read(4096))
            if "asset.meta" in parts:
                copy(parts["asset.meta"], out / f"{path}.meta")
            if "asset" in parts:
                copy(parts["asset"], out / path)
                found.append((path, parts["asset"].size))

    found.sort()
    rest = list(found)
    for kind, suffixes in KINDS.items():
        group = [f for f in found if f[0].suffix.lower() in suffixes]
        rest = [f for f in rest if f not in group]
        print(f"\n{kind} ({len(group)})")
        for path, size in group:
            print(f"  {size:>10}  {path}")
    print(f"\nOther ({len(rest)})")
    for path, size in rest:
        print(f"  {size:>10}  {path}")


if __name__ == "__main__":
    main()
