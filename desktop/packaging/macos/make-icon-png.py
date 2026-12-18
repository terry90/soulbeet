#!/usr/bin/env python3
"""Draws the macOS app icon (1024x1024 PNG) from the Soulbeet pixel-art logo.

The logo SVG is a set of rectangles. The icon is the logo on the brand's dark
background, in a macOS rounded square (824 px body in a 1024 px canvas).
Usage: make-icon-png.py <logo.svg> <out.png>"""
import re
import struct
import sys
import zlib

SIZE, BODY, RADIUS, LOGO = 1024, 824, 185, 576
BG = (13, 7, 24)


def main(svg_path, out_path):
    svg = open(svg_path).read()
    paths = re.findall(r'<path fill="#([0-9a-fA-F]{6})" d="([^"]*)"', svg)
    cell = LOGO // 64
    off = (SIZE - LOGO) // 2
    logo = {}
    for color, d in paths:
        rgb = tuple(int(color[i:i + 2], 16) for i in (0, 2, 4))
        for seg in d.split("M")[1:]:
            x, y, w, h = map(int, re.match(r"(\d+) (\d+)h(\d+)v(\d+)", seg).groups())
            for ly in range(y, y + h):
                for lx in range(x, x + w):
                    logo[(lx, ly)] = rgb
    margin = (SIZE - BODY) // 2
    rows = bytearray()
    for py in range(SIZE):
        rows.append(0)
        for px in range(SIZE):
            # Rounded-square mask, 4x vertical supersampling is not needed at this size.
            bx = min(max(px, margin + RADIUS), SIZE - margin - RADIUS - 1)
            by = min(max(py, margin + RADIUS), SIZE - margin - RADIUS - 1)
            dist = ((px - bx) ** 2 + (py - by) ** 2) ** 0.5
            inside = margin <= px < SIZE - margin and margin <= py < SIZE - margin
            alpha = 0 if not inside else max(0.0, min(1.0, RADIUS + 0.5 - dist))
            lx, ly = (px - off) // cell, (py - off) // cell
            rgb = logo.get((lx, ly), BG) if 0 <= px - off < LOGO and 0 <= py - off < LOGO else BG
            rows += bytes(rgb) + bytes([int(alpha * 255)])

    def chunk(tag, data):
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data))

    png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", SIZE, SIZE, 8, 6, 0, 0, 0))
    png += chunk(b"IDAT", zlib.compress(bytes(rows), 9)) + chunk(b"IEND", b"")
    open(out_path, "wb").write(png)


if __name__ == "__main__":
    main(*sys.argv[1:3])
