#!/usr/bin/env python3
"""Render the app icons from their SVG drawings (macOS only: uses swift and iconutil).

For each app it writes <name>.png (1024 px, the window icon and Linux),
<name>.icns (macOS) and <name>.ico (Windows). Run it after changing an SVG.
"""
import os, shutil, struct, subprocess, sys, tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
APPS = ["railcraft", "railcraft-trains"]


def render(svg, png, size):
    subprocess.run(["swift", os.path.join(HERE, "render-svg.swift"), svg, png, str(size)], check=True)


def write_ico(pngs, out):
    """An .ico holding PNG images (Windows Vista and later read these)."""
    data = [open(p, "rb").read() for _, p in pngs]
    head = struct.pack("<HHH", 0, 1, len(pngs))
    offset = 6 + 16 * len(pngs)
    entries = b""
    for (size, _), d in zip(pngs, data):
        dim = 0 if size >= 256 else size
        entries += struct.pack("<BBBBHHII", dim, dim, 0, 0, 1, 32, len(d), offset)
        offset += len(d)
    with open(out, "wb") as f:
        f.write(head + entries + b"".join(data))


for app in APPS:
    svg = os.path.join(HERE, f"{app}.svg")
    with tempfile.TemporaryDirectory() as tmp:
        iconset = os.path.join(tmp, f"{app}.iconset")
        os.mkdir(iconset)
        sizes = {}
        for size in [16, 32, 48, 64, 128, 256, 512, 1024]:
            p = os.path.join(tmp, f"{size}.png")
            render(svg, p, size)
            sizes[size] = p
        for base in [16, 32, 128, 256, 512]:
            shutil.copy(sizes[base], os.path.join(iconset, f"icon_{base}x{base}.png"))
            shutil.copy(sizes[base * 2], os.path.join(iconset, f"icon_{base}x{base}@2x.png"))
        subprocess.run(["iconutil", "-c", "icns", iconset, "-o", os.path.join(HERE, f"{app}.icns")], check=True)
        write_ico([(s, sizes[s]) for s in [16, 32, 48, 64, 128, 256]], os.path.join(HERE, f"{app}.ico"))
        shutil.copy(sizes[1024], os.path.join(HERE, f"{app}.png"))
    print(f"{app}: png, icns, ico")
