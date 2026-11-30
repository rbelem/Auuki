#!/usr/bin/env python3
"""Fail when a screencap PNG shows a blank (black) Rune surface.

Rune draws a dark theme, so "not black" is not "mostly light". The check
requires a few percent of pixels above the black floor, at least one near-white
pixel and some colour. A black SurfaceView with only system bars fails all
three. The PNG decoder is stdlib-only so the check runs inside devbox.

Usage: scripts/check_screen_not_black.py target/snap/android-x86_64.png
Exit 0 when the frame has content, 1 when it is blank.
"""

from __future__ import annotations

import struct
import sys
import zlib

# The dark theme sits at #1f1f1f; a black SurfaceView is #000000. Counting
# only pixels above #1f1f1f keeps the theme background out and leaves text,
# tiles and the graph, while a black frame with grey system bars stays at zero.
MIN_BRIGHT_FRACTION = 0.02
BRIGHT_LEVEL = 31
COLOR_LEVEL = 16
NEAR_WHITE = 200


def decode_png(path: str) -> tuple[int, int, int, bytes]:
    with open(path, "rb") as handle:
        data = handle.read()
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        raise ValueError("not a PNG")
    pos = 8
    idat = bytearray()
    width = height = color = None
    while pos < len(data):
        length = struct.unpack(">I", data[pos : pos + 4])[0]
        kind = data[pos + 4 : pos + 8]
        chunk = data[pos + 8 : pos + 8 + length]
        pos += 12 + length
        if kind == b"IHDR":
            width, height, bit, color, _, _, interlace = struct.unpack(
                ">IIBBBBB", chunk
            )
            if bit != 8 or color not in (2, 6) or interlace != 0:
                raise ValueError("unsupported PNG (need 8-bit RGB/RGBA, no interlace)")
        elif kind == b"IDAT":
            idat += chunk
        elif kind == b"IEND":
            break
    if width is None or height is None or color is None:
        raise ValueError("missing IHDR")
    channels = 3 if color == 2 else 4
    stride = width * channels
    raw = zlib.decompress(bytes(idat))
    out = bytearray()
    prev = bytearray(stride)
    at = 0
    for _ in range(height):
        filter_type = raw[at]
        at += 1
        line = bytearray(raw[at : at + stride])
        at += stride
        if filter_type == 0:
            pass
        elif filter_type == 1:
            for i in range(channels, stride):
                line[i] = (line[i] + line[i - channels]) & 0xFF
        elif filter_type == 2:
            for i in range(stride):
                line[i] = (line[i] + prev[i]) & 0xFF
        elif filter_type == 3:
            for i in range(stride):
                left = line[i - channels] if i >= channels else 0
                line[i] = (line[i] + ((left + prev[i]) // 2)) & 0xFF
        elif filter_type == 4:
            for i in range(stride):
                left = line[i - channels] if i >= channels else 0
                up = prev[i]
                up_left = prev[i - channels] if i >= channels else 0
                estimate = left + up - up_left
                pa = abs(estimate - left)
                pb = abs(estimate - up)
                pc = abs(estimate - up_left)
                predictor = (
                    left if pa <= pb and pa <= pc else (up if pb <= pc else up_left)
                )
                line[i] = (line[i] + predictor) & 0xFF
        else:
            raise ValueError(f"bad PNG filter {filter_type}")
        out += line
        prev = line
    return width, height, channels, bytes(out)


def main(argv: list[str]) -> int:
    allow_monochrome = "--allow-monochrome" in argv[1:]
    paths = [value for value in argv[1:] if not value.startswith("--")]
    if len(paths) != 1:
        print(
            "usage: check_screen_not_black.py [--allow-monochrome] <screencap.png>",
            file=sys.stderr,
        )
        return 2
    try:
        width, height, channels, pixels = decode_png(paths[0])
    except (OSError, ValueError, IndexError, struct.error, zlib.error) as error:
        print(f"screen: cannot read {paths[0]}: {error}", file=sys.stderr)
        return 1
    total = width * height
    bright = 0
    colored = 0
    peak = 0
    for at in range(0, len(pixels), channels):
        red, green, blue = pixels[at], pixels[at + 1], pixels[at + 2]
        high = max(red, green, blue)
        low = min(red, green, blue)
        peak = max(peak, high)
        if high > BRIGHT_LEVEL:
            bright += 1
        if high - low > COLOR_LEVEL:
            colored += 1
    bright_fraction = bright / total
    # A headless Rune scene can be legitimately monochrome (the editor is all
    # greys); the tree and projection goldens already prove it drew something.
    has_colour = colored > 0 or allow_monochrome
    ok = bright_fraction >= MIN_BRIGHT_FRACTION and peak >= NEAR_WHITE and has_colour
    print(
        f"screen: {'content' if ok else 'blank'} {width}x{height} "
        f"bright={bright_fraction:.3f} colored={colored / total:.3f} peak={peak}"
    )
    return 0 if ok else 1


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
