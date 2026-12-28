"""The two font files Upfit makes itself. Run from the repository root:

    uv run --no-project --with fonttools --with shapely python tools/fonts/make_fonts.py signs
    uv run --no-project --with fonttools --with shapely python tools/fonts/make_fonts.py digits <folder with the original Barlow files>

signs   apps/upfit-app/assets/fonts/UpfitSigns.ttf: the arrows, triangles, ticks, crosses and warning signs that
        stand between words. Barlow has none of them, and egui's fallback fonts draw them in another weight and
        size. Drawn here as strokes of Barlow's thickness, on the middle of its capitals.
digits  Barlow (version 1.408 from github.com/jpt/barlow) with its own equal-width digits as the default ones,
        so that numbers stand in columns. Nothing else is changed.
"""
import math
import pathlib
import sys

from fontTools.fontBuilder import FontBuilder
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.ttLib import TTFont
from shapely.affinity import rotate, scale, translate
from shapely.geometry import LineString, Point, Polygon
from shapely.geometry.polygon import orient
from shapely.ops import unary_union

OUT = pathlib.Path("apps/upfit-app/assets/fonts")
W = 86  # Barlow Regular's stem at 1000 units, a little stronger so that a sign holds beside words
MID = 350  # the middle of the capitals


def line(*pts, w=W, closed=False):
    pts = list(pts) + ([pts[0]] if closed else [])
    return LineString(pts).buffer(w / 2, quad_segs=5, cap_style="round", join_style="round")


def both(*shapes):
    return unary_union(shapes)


def ring(r, w=W, cx=0, cy=0):
    return Point(cx, cy).buffer(r + w / 2, quad_segs=12).difference(Point(cx, cy).buffer(r - w / 2, quad_segs=12))


def arrow(angle, half=250):
    return rotate(both(line((-half, 0), (half, 0)), line((half - 190, 190), (half, 0), (half - 190, -190))), angle, origin=(0, 0))


def triangle(angle, r=250):
    p = Polygon([(r * 0.85, 0), (-r * 0.62, r * 0.88), (-r * 0.62, -r * 0.88)]).buffer(26, quad_segs=4)
    return rotate(p, angle, origin=(0, 0))


def turn(clockwise):
    pts = [(230 * math.cos(math.radians(a)), 230 * math.sin(math.radians(a))) for a in range(40, 331, 10)]
    s = both(line(*pts), line((176, 330), (176, 148), (-6, 148)))
    return s if clockwise else scale(s, -1, 1, origin=(0, 0))


def warning():
    edge = line((-290, -235), (0, 290), (290, -235), closed=True)
    return both(edge, line((0, 95), (0, -45), w=80), Point(0, -145).buffer(50, quad_segs=6))


def star(n, r, k):
    pts = []
    for i in range(2 * n):
        a = math.radians(90 + 180 * i / n)
        q = r if i % 2 == 0 else r * k
        pts.append((q * math.cos(a), q * math.sin(a)))
    return Polygon(pts).buffer(12, quad_segs=3)


def sun(rays, inner, a, b):
    s = [Point(0, 0).buffer(inner, quad_segs=10)]
    for i in range(rays):
        t = 2 * math.pi * i / rays
        s.append(line((a * math.cos(t), a * math.sin(t)), (b * math.cos(t), b * math.sin(t)), w=70))
    return both(*s)


def box(x0, y0, x1, y1, w=W):
    return line((x0, y0), (x1, y0), (x1, y1), (x0, y1), closed=True, w=w)


cross = both(line((-185, -185), (185, 185)), line((-185, 185), (185, -185)))
tick = line((-245, -20), (-70, -195), (250, 195))
delta = both(ring(150, cx=0, cy=-190), line((-40, -48), (-150, 170), (-100, 290), (60, 310), (150, 270)))
SIGNS = {
    0x03B4: delta,
    0x2139: both(ring(270), line((0, 20), (0, -140), w=80), Point(0, 140).buffer(52, quad_segs=6)),  # information
    0x2190: arrow(180), 0x2191: arrow(90), 0x2192: arrow(0), 0x2193: arrow(-90),
    0x2194: both(arrow(0, 290), arrow(180, 290)),
    0x2196: arrow(135), 0x2197: arrow(45), 0x2198: arrow(-45), 0x2199: arrow(-135),
    0x21BA: turn(False), 0x21BB: turn(True), 0x27F2: turn(False), 0x27F3: turn(True),
    0x2205: both(ring(225), line((-250, -250), (250, 250))),  # nothing
    0x2261: both(*[line((-220, y), (220, y)) for y in (160, 0, -160)]),
    0x22EF: both(*[Point(x, 0).buffer(52, quad_segs=6) for x in (-190, 0, 190)]),
    0x229E: both(box(-250, -250, 250, 250), line((-120, 0), (120, 0)), line((0, -120), (0, 120))),
    0x2302: line((-260, 20), (0, 260), (260, 20), (190, 20), (190, -240), (-190, -240), (-190, 20), closed=True),
    0x25B2: triangle(90), 0x25B6: triangle(0), 0x25BC: triangle(-90), 0x25C0: triangle(180),
    0x25B4: triangle(90, 170), 0x25B8: triangle(0, 170), 0x25BE: triangle(-90, 170), 0x25C2: triangle(180, 170),
    0x25CF: Point(0, 0).buffer(170, quad_segs=12),
    0x25D0: both(ring(230), Point(0, 0).buffer(240, quad_segs=12).intersection(Polygon([(-300, -300), (0, -300), (0, 300), (-300, 300)]))),
    0x2600: sun(8, 125, 215, 290),
    0x2605: star(5, 320, 0.42),
    0x26A0: warning(),
    0x2713: tick, 0x2714: tick, 0x2715: cross, 0x2716: cross, 0x2717: cross,
    0x2739: sun(12, 100, 170, 290),
    0x2913: both(line((0, 290), (0, -90)), line((-170, 60), (0, -110), (170, 60)), line((-230, -250), (230, -250))),
    0x2922: both(line((-230, -230), (230, 230)), line((60, 230), (230, 230), (230, 60)), line((-60, -230), (-230, -230), (-230, -60))),
    0x29C9: both(box(-270, -270, 90, 90), line((-90, 150), (-90, 270), (270, 270), (270, -90), (150, -90))),
    0x1F50D: both(ring(180, cx=-60, cy=60), line((75, -75), (265, -265), w=104)),  # search
    0x1F512: both(Polygon([(-215, -270), (215, -270), (215, 40), (-215, 40)]).buffer(24, quad_segs=4),
                  line(*[(135 * math.cos(math.radians(a)), 140 + 135 * math.sin(math.radians(a))) for a in range(0, 181, 15)]),
                  line((-135, 140), (-135, 20)), line((135, 140), (135, 20))),
}


def draw(shape):
    pen = TTGlyphPen(None)
    for poly in getattr(shape, "geoms", [shape]):
        # outlines clockwise, holes the other way: what TrueType expects
        poly = orient(poly.simplify(1.5), sign=-1.0)
        for r in [poly.exterior, *poly.interiors]:
            pts = [(round(x), round(y)) for x, y in r.coords[:-1]]
            pen.moveTo(pts[0])
            for p in pts[1:]:
                pen.lineTo(p)
            pen.closePath()
    return pen.glyph()


def signs():
    glyphs, widths = {".notdef": TTGlyphPen(None).glyph()}, {".notdef": (500, 0)}
    cmap = {}
    for u, shape in sorted(SIGNS.items()):
        x0, _, x1, _ = shape.bounds
        g = f"u{u:04X}"
        shape = translate(shape, 60 - x0, MID)
        glyphs[g], widths[g], cmap[u] = draw(shape), (round(x1 - x0 + 120), 60), g
    fb = FontBuilder(1000, isTTF=True)
    fb.setupGlyphOrder(list(glyphs))
    fb.setupCharacterMap(cmap)
    fb.setupGlyf(glyphs)
    fb.setupHorizontalMetrics(widths)
    # Barlow's line, so that a sign does not make a row higher
    fb.setupHorizontalHeader(ascent=1000, descent=-200)
    fb.setupNameTable({"familyName": "Upfit Signs", "styleName": "Regular", "copyright": "The Upfit authors, GPL-3.0-or-later", "version": "Version 1.0"})
    fb.setupOS2(sTypoAscender=1000, sTypoDescender=-200, usWinAscent=1000, usWinDescent=200, sxHeight=506, sCapHeight=700)
    fb.setupPost()
    # the same bytes on every run
    fb.font["head"].created = fb.font["head"].modified = 3_849_984_000
    fb.font.recalcTimestamp = False
    fb.save(OUT / "UpfitSigns.ttf")
    print(len(SIGNS), "signs", (OUT / "UpfitSigns.ttf").stat().st_size, "bytes")


def digits(src):
    for w in ("Regular", "Medium", "SemiBold"):
        f = TTFont(pathlib.Path(src) / f"Barlow-{w}.ttf", recalcTimestamp=False)
        gsub, sub = f["GSUB"].table, {}
        for fr in gsub.FeatureList.FeatureRecord:
            if fr.FeatureTag == "tnum":
                for li in fr.Feature.LookupListIndex:
                    for st in gsub.LookupList.Lookup[li].SubTable:
                        sub.update(getattr(getattr(st, "ExtSubTable", st), "mapping", {}))
        for t in f["cmap"].tables:
            if t.isUnicode():
                for u in range(0x30, 0x3A):
                    t.cmap[u] = sub.get(t.cmap[u], t.cmap[u])
        wide = {f["hmtx"][f.getBestCmap()[u]][0] for u in range(0x30, 0x3A)}
        assert len(wide) == 1, wide
        f.save(OUT / f"Barlow-{w}.ttf")
        print("Barlow", w, "digit width", wide.pop())


if __name__ == "__main__":
    if sys.argv[1:] == ["signs"]:
        signs()
    elif len(sys.argv) == 3 and sys.argv[1] == "digits":
        digits(sys.argv[2])
    else:
        sys.exit(__doc__)
