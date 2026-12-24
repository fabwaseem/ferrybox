# SPDX-License-Identifier: AGPL-3.0-only
# Copyright (C) 2026 Waseem Anjum
"""Puts the pictures the documentation uses into docs/screenshots, compressed.

Run node e2e/shots.ts first. Needs Pillow: python scripts/screenshots.py
"""
import pathlib
from PIL import Image

root = pathlib.Path(__file__).resolve().parent.parent
WANTED = {"live": "delivered", "compare": "compare", "logbook": "logbook", "crossing": "transfers", "first-visit": "first-visit"}
target = root / "docs" / "screenshots"
target.mkdir(parents=True, exist_ok=True)
for name, new in WANTED.items():
    source = next((root / "test-results" / "screens").glob(f"*-{name}-light.png"))
    small = Image.open(source).convert("RGB").quantize(256, dither=Image.Dither.NONE)
    small.save(target / f"{new}.png", optimize=True)
    print(new, (target / f"{new}.png").stat().st_size)
