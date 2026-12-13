#!/usr/bin/env python3
"""Rebuild the CrimsonInstall fallback icon (development only; requires Pillow)."""

from __future__ import annotations

import argparse
from io import BytesIO
from pathlib import Path
import struct

from PIL import Image, ImageDraw

OUTPUT = Path(__file__).resolve().parents[1] / "assets/icon.ico"
SIZES = (16, 24, 32, 48, 64, 128, 256)


def frame(size: int) -> Image.Image:
    if size == 16:
        image = Image.new("RGBA", (16, 16))
        draw = ImageDraw.Draw(image)
        draw.polygon([(4, 1), (11, 1), (14, 4), (12, 6), (10, 4), (5, 4),
                      (3, 6), (3, 9), (5, 11), (10, 11), (12, 9), (14, 11),
                      (11, 14), (4, 14), (0, 10), (0, 5)], "#650C1C")
        draw.polygon([(4, 2), (11, 2), (13, 4), (12, 5), (10, 3), (5, 3),
                      (2, 6), (2, 9), (5, 12), (10, 12), (12, 10), (13, 11),
                      (11, 13), (4, 13), (1, 10), (1, 5)], "#D23928")
        draw.polygon([(8, 5), (11, 7), (8, 8), (5, 7)], "#FFE9B9")
        draw.polygon([(5, 8), (7, 9), (7, 11), (5, 10)], "#D7AC73")
        draw.polygon([(8, 9), (11, 8), (11, 10), (8, 11)], "#AA7756")
        return image

    image = Image.new("RGBA", (size * 4, size * 4))
    draw = ImageDraw.Draw(image)
    factor = size * 4 / 64

    def poly(points: list[tuple[int, int]], fill: str) -> None:
        draw.polygon([(round(x * factor), round(y * factor)) for x, y in points], fill)

    # Angular C, open toward the small package. No wordmark or typeface needed.
    poly([(18, 4), (45, 4), (59, 18), (49, 27), (41, 20), (23, 20),
          (15, 28), (15, 36), (23, 44), (41, 44), (49, 37), (59, 46),
          (45, 60), (18, 60), (4, 46), (4, 18)], "#650C1C")
    poly([(20, 7), (44, 7), (56, 18), (49, 23), (42, 17), (22, 17),
          (12, 27), (12, 37), (22, 47), (42, 47), (49, 41), (56, 46),
          (44, 57), (20, 57), (7, 44), (7, 20)], "#D23928")
    poly([(20, 7), (44, 7), (50, 13), (22, 13), (12, 24), (7, 20)], "#F25D3D")
    poly([(20, 51), (44, 51), (49, 47), (56, 46), (44, 57), (20, 57),
          (7, 44), (12, 41)], "#9A1827")
    poly([(32, 21), (45, 28), (32, 35), (19, 28)], "#FFE9B9")
    poly([(19, 30), (31, 37), (31, 45), (19, 38)], "#D7AC73")
    poly([(33, 37), (45, 30), (45, 38), (33, 45)], "#AA7756")
    return image.resize((size, size), Image.Resampling.LANCZOS)


def icon() -> bytes:
    header = struct.pack("<HHH", 0, 1, len(SIZES))
    offset = len(header) + 16 * len(SIZES)
    directory, payload = [], []
    for size in SIZES:
        stream = BytesIO()
        frame(size).save(stream, format="PNG", optimize=True)
        data = stream.getvalue()
        directory.append(struct.pack("<BBBBHHII", size % 256, size % 256, 0, 0, 0, 32, len(data), offset))
        payload.append(data)
        offset += len(data)
    return b"".join([header, *directory, *payload])


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="compare without writing the file")
    args = parser.parse_args()
    data = icon()
    if args.check:
        if OUTPUT.read_bytes() != data:
            raise SystemExit("assets/icon.ico does not match the icon source.")
    else:
        OUTPUT.write_bytes(data)


if __name__ == "__main__":
    main()
