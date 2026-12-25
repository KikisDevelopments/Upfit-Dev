#!/usr/bin/env python3
"""Make apps/upfit-app/resources/upfit.ico from the approved mark (assets/brand/upfit-eurostyle-icon.svg).

The mark is read from the SVG and not changed. It sits on the dark plate of the other Upfit icons
(#1E1E1E, corner radius 170/1024), because its light grey would vanish on a white window.
Only the standard library is used, and the same input always gives the same file.

  python tools/release/make_icon.py [--png preview.png]
"""
import re
import struct
import sys
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SVG = ROOT / "assets/brand/upfit-eurostyle-icon.svg"
OUT = ROOT / "apps/upfit-app/resources/upfit.ico"
SIZES = [16, 20, 24, 32, 40, 48, 64, 128, 256]
PLATE = (0x1E, 0x1E, 0x1E)
RADIUS = 170 / 1024
SS = 8  # sub-samples per pixel and direction


def path_polygons(d):
    """Polygons of an SVG path with the absolute commands M H V L Q Z (all the mark uses)."""
    tok = re.findall(r"[A-Za-z]|-?\d+(?:\.\d+)?", d)
    polys, cur, x, y, i, cmd = [], [], 0.0, 0.0, 0, ""

    def num():
        nonlocal i
        i += 1
        return float(tok[i - 1])

    while i < len(tok):
        if tok[i].isalpha():
            cmd = tok[i]
            i += 1
        if cmd == "Z":
            polys.append(cur)
            cur = []
        elif cmd == "M":
            x, y = num(), num()
            cur, cmd = [(x, y)], "L"
        elif cmd == "L":
            x, y = num(), num()
            cur.append((x, y))
        elif cmd == "H":
            x = num()
            cur.append((x, y))
        elif cmd == "V":
            y = num()
            cur.append((x, y))
        elif cmd == "Q":
            cx, cy, ex, ey = num(), num(), num(), num()
            for k in range(1, 17):
                t = k / 16
                cur.append(((1 - t) ** 2 * x + 2 * t * (1 - t) * cx + t * t * ex, (1 - t) ** 2 * y + 2 * t * (1 - t) * cy + t * t * ey))
            x, y = ex, ey
        else:
            sys.exit(f"make_icon: path command {cmd!r} is not supported")
    return polys


def coverage(polys, size):
    """Share of every pixel the polygons cover (even-odd rule), SS x SS samples."""
    n = size * SS
    cov = [0] * (size * size)
    for sy in range(n):
        yy = (sy + 0.5) / SS
        xs = []
        for p in polys:
            for (x0, y0), (x1, y1) in zip(p, p[1:] + p[:1]):
                if (y0 <= yy) != (y1 <= yy):
                    xs.append(x0 + (yy - y0) * (x1 - x0) / (y1 - y0))
        xs.sort()
        row = sy // SS * size
        for a, b in zip(xs[::2], xs[1::2]):
            for sx in range(max(0, round(a * SS)), min(n, round(b * SS))):
                cov[row + sx // SS] += 1
    return [c / (SS * SS) for c in cov]


def plate(size):
    r = RADIUS * size
    k = 0.5522847498
    s, pts = float(size), []

    def corner(p0, p1, p2, p3):
        for i in range(17):
            t = i / 16
            u = 1 - t
            pts.append(tuple(u**3 * a + 3 * u * u * t * b + 3 * u * t * t * c + t**3 * e for a, b, c, e in zip(p0, p1, p2, p3)))

    q = r * (1 - k)
    corner((0, r), (0, q), (q, 0), (r, 0))
    corner((s - r, 0), (s - q, 0), (s, q), (s, r))
    corner((s, s - r), (s, s - q), (s - q, s), (s - r, s))
    corner((r, s), (q, s), (0, s - q), (0, s - r))
    return [pts]


def render(svg, size):
    """RGBA rows, straight alpha."""
    vx, vy, vw, vh = map(float, re.findall(r'viewBox="([^"]+)"', svg)[0].split())
    ys = [y for d in re.findall(r' d="([^"]+)"', svg) for p in path_polygons(d) for _, y in p]
    vy = (min(ys) + max(ys) - vh) / 2  # the SVG has the mark low in its square; on a plate it goes in the middle
    k = size / vw
    alpha = coverage(plate(size), size)
    rgb = [list(PLATE) for _ in range(size * size)]
    for fill, d in re.findall(r'<path fill="#([0-9A-Fa-f]{6})" d="([^"]+)"', svg):
        colour = bytes.fromhex(fill)
        polys = [[((x - vx) * k, (y - vy) * k) for x, y in p] for p in path_polygons(d)]
        for px, c in zip(rgb, coverage(polys, size)):
            if c:
                for j in range(3):
                    px[j] += (colour[j] - px[j]) * c
    return [bytes([round(v) for v in p] + [round(a * 255)]) for p, a in zip(rgb, alpha)]


def png(px, size):
    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    raw = b"".join(b"\0" + b"".join(px[y * size : (y + 1) * size]) for y in range(size))
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b"")


def bmp(px, size):
    """32-bit bitmap as icons store it: bottom row first, then an empty 1-bit mask."""
    rows = b"".join(bytes([p[2], p[1], p[0], p[3]]) for y in reversed(range(size)) for p in px[y * size : (y + 1) * size])
    mask = bytes((size + 31) // 32 * 4 * size)
    return struct.pack("<IiiHHIIiiII", 40, size, size * 2, 1, 32, 0, len(rows) + len(mask), 0, 0, 0, 0) + rows + mask


def main():
    svg = SVG.read_text(encoding="utf-8")
    images = []
    for s in SIZES:
        px = render(svg, s)
        images.append((s, png(px, s) if s >= 256 else bmp(px, s)))
        if s == 256 and "--png" in sys.argv:
            Path(sys.argv[sys.argv.index("--png") + 1]).write_bytes(images[-1][1])
    head, body, at = struct.pack("<HHH", 0, 1, len(images)), b"", 6 + 16 * len(images)
    for s, data in images:
        head += struct.pack("<BBBBHHII", s % 256, s % 256, 0, 0, 1, 32, len(data), at + len(body))
        body += data
    OUT.write_bytes(head + body)
    print(f"{OUT.relative_to(ROOT).as_posix()}: {len(head + body)} bytes, sizes {SIZES}")


if __name__ == "__main__":
    main()
