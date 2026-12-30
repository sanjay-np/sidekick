#!/usr/bin/env python3
"""Prints the licences of all libraries that are compiled into sidekick: they have to go with the program.

    tools/licences.py x86_64-unknown-linux-gnu > THIRD-PARTY-LICENCES.txt
"""
import json, pathlib, re, subprocess, sys

ROOT = pathlib.Path(__file__).resolve().parents[1]
NAMES = re.compile(r"(licen[sc]e|copying|notice|unlicense)", re.I)

meta = json.loads(subprocess.check_output(
    ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", sys.argv[1]], cwd=ROOT))
packages = {package["id"]: package for package in meta["packages"]}
nodes = {node["id"]: node for node in meta["resolve"]["nodes"]}
root = meta["resolve"]["root"]

# What is only needed to build or test her isn't in the program.
used, todo = set(), [root]
while todo:
    this = todo.pop()
    if this not in used:
        used.add(this)
        todo += [dep["pkg"] for dep in nodes[this]["deps"] if any(kind["kind"] is None for kind in dep["dep_kinds"])]
used.remove(root)

# Many share the same text: it is printed once, below all their names.
texts = {}
for package in sorted((packages[this] for this in used), key=lambda package: (package["name"], package["version"])):
    title = f"{package['name']} {package['version']} ({package['license']}) {package['repository'] or ''}".strip()
    folder = pathlib.Path(package["manifest_path"]).parent
    files = sorted(file for file in folder.iterdir() if file.is_file() and NAMES.match(file.name))
    found = [file.read_text(errors="replace").strip() for file in files]
    if not found:
        if package["license"] != "MIT":
            sys.exit(f"licences.py: {title} brings no licence text")
        # The terms are the same as ours, only the names differ.
        terms = (ROOT / "LICENSE").read_text().split("\n\n", 2)[2].strip()
        found = [f"MIT License\n\nCopyright (c) {', '.join(package['authors']) or 'its authors'}\n\n{terms}"]
    for text in found:
        texts.setdefault(text, []).append(title)

print("Sidekick contains these libraries. Thank you!")
for text, titles in texts.items():
    print("\n" + "=" * 100, *titles, "-" * 100, text, sep="\n")
