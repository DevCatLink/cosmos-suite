#!/usr/bin/env python3
"""Packs the suite's app icons (apps/icons/out/png/<app>/48.png, made by apps/icons/make_icons.py) into
assets/app_icons.rgba for the Cosmos Update window (48x48 RGBA per app, in suite::APPS order), and
copies the 96 px Cosmos Update icon to assets/update.png (the toast icon). Rerun after the icons change."""
import os, sys
from PIL import Image

HERE = os.path.dirname(os.path.abspath(__file__))
ICONS = os.path.join(HERE, "..", "..", "icons", "out", "png")
ASSETS = os.path.join(HERE, "..", "assets")
APPS = ["Video", "Gallery", "Photo", "Motion", "Files", "Settings", "Taskbar", "Desktop", "Chat", "Select",
        "Share", "Mail", "Index", "Record", "Display", "Tasks", "Play", "Update", "Relay", "Messenger", "Lock", "Write", "Music", "Lounge", "Notes", "Trade"]
S = 48
out = bytearray()
for a in APPS:
    p = os.path.join(ICONS, a.lower(), f"{S}.png")
    im = Image.open(p).convert("RGBA")
    if im.size != (S, S):
        im = im.resize((S, S), Image.LANCZOS)
    out += im.tobytes()
open(os.path.join(ASSETS, "app_icons.rgba"), "wb").write(out)
Image.open(os.path.join(ICONS, "update", "96.png")).save(os.path.join(ASSETS, "update.png"), optimize=True)
print(len(APPS), "icons,", len(out), "bytes")
