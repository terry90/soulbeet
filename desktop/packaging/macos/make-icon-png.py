#!/usr/bin/env python3
"""Draws the macOS app icon (1024x1024 PNG) from the Soulbeet pixel-art logo.

The logo SVG is a set of rectangles. The icon is the logo on the brand's dark
background, in a macOS rounded square (824 px body in a 1024 px canvas).
Usage: make-icon-png.py <logo.svg> <out.png>"""
import re
import struct
import sys
import xml.etree.ElementTree as ET
import zlib

SIZE, BODY, RADIUS, LOGO = 1024, 824, 185, 576
BG = (13, 7, 24)
HEX_COLOR_RE = re.compile(r"#([0-9a-fA-F]{6})")
RECT_SEG_RE = re.compile(
    r"\s*(\d+)\s+(\d+)\s*h\s*(\d+)\s*v\s*(\d+)\s*h\s*(-\d+)\s*[zZ]\s*"
)


def parse_logo(svg_path):
    try:
        with open(svg_path, "r", encoding="utf-8") as fh:
            root = ET.parse(fh).getroot()
    except (OSError, ET.ParseError) as exc:
        raise SystemExit(f"Failed to read SVG {svg_path}: {exc}") from exc

    logo = {}
    rect_count = 0
    for elem in root.iter():
        if elem.tag.rsplit("}", 1)[-1] != "path":
            continue
        fill = elem.attrib.get("fill")
        d = elem.attrib.get("d")
        if fill is None or d is None:
            raise SystemExit(f"SVG <path> is missing required fill or d attribute in {svg_path}")
        color_match = HEX_COLOR_RE.fullmatch(fill.strip())
        if not color_match:
            raise SystemExit(f"Unsupported SVG fill color {fill!r} in {svg_path}")
        color = color_match.group(1)
        rgb = tuple(int(color[i:i + 2], 16) for i in (0, 2, 4))

        d_stripped = d.strip()
        if not d_stripped.startswith("M"):
            raise SystemExit(f"Unsupported SVG path data {d!r} in {svg_path}")
        for seg in d_stripped.split("M")[1:]:
            match = RECT_SEG_RE.fullmatch(seg)
            if not match:
                raise SystemExit(f"Failed to parse SVG path segment 'M{seg}' in {svg_path}")
            x, y, w, h, back_w = map(int, match.groups())
            if back_w != -w:
                raise SystemExit(f"Non-rectangular SVG path segment 'M{seg}' in {svg_path}")
            rect_count += 1
            for ly in range(y, y + h):
                for lx in range(x, x + w):
                    logo[(lx, ly)] = rgb

    if rect_count == 0 or not logo:
        raise SystemExit(f"No logo rectangles extracted from {svg_path}")
    return logo


def main(svg_path, out_path):
    logo = parse_logo(svg_path)
    cell = LOGO // 64
    off = (SIZE - LOGO) // 2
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
        crc = zlib.crc32(tag + data) & 0xFFFFFFFF
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", crc)

    png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", SIZE, SIZE, 8, 6, 0, 0, 0))
    png += chunk(b"IDAT", zlib.compress(bytes(rows), 9)) + chunk(b"IEND", b"")
    with open(out_path, "wb") as fh:
        fh.write(png)


if __name__ == "__main__":
    if len(sys.argv) != 3:
        raise SystemExit("Usage: make-icon-png.py <logo.svg> <out.png>")
    main(sys.argv[1], sys.argv[2])
