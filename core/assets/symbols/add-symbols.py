#!/usr/bin/env python3
"""Add the handout symbols to the bundled faces, from a face that has them.

Why this exists: the edit path sets text the page font cannot draw in one of the
bundled faces. Three marks his handouts use as bullets and emphasis - the black
star (U+2605), the pencil (U+270E) and the small black square (U+25AA) - were in
none of them, so an edit to a line carrying one was refused outright.

Only the DejaVu faces are touched. The glyphs are DejaVu's own, so a modified
file stays a DejaVu file under DejaVu's licence; the Noto faces are left exactly
as they shipped, because the OFL forbids shipping a modified face under a
reserved name.

The glyphs are copied, not borrowed by reference: each outline is drawn into the
target face with a new glyph name (uniXXXX), its advance is copied, and the code
point is added to every Unicode cmap subtable. Nothing else in the face changes,
so the metrics the page was measured with stay where they were.

Source: DejaVu Sans 2.37 (Bitstream Vera + Arev licence, permissive, allows
bundling and modification). DejaVu is already the family behind the bundled
Arabic faces. The notice travels in the fonts' own name tables and in
NOTICE-symbols.txt beside this script.

Run from the repository root:

    python3 core/assets/symbols/add-symbols.py [--check]
"""
import argparse
import os
import sys

from fontTools.ttLib import TTFont
from fontTools.pens.boundsPen import BoundsPen
from fontTools.pens.transformPen import TransformPen
from fontTools.pens.ttGlyphPen import TTGlyphPen

HERE = os.path.dirname(os.path.abspath(__file__))
ASSETS = os.path.dirname(HERE)

SOURCE = os.environ.get("DEJAVU_SANS", "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf")

# The two marks that refused: the star (44 runs) and the pencil (23). The small
# square is deliberately not here - see NOTICE-symbols.txt - because the runs that
# carry it are one text run holding two colours, and rewriting such a run collapses
# the colour and moves the Arabic line, which is a fault in the run rewrite and not
# in the font. Those runs stay refused, and the message names the symbol.
SYMBOLS = [
    0x2605,  # BLACK STAR
    0x270E,  # LOWER RIGHT PENCIL
]

# A copied mark is drawn at the size its own face draws it, which is the size the
# page showed. The star is the one that needed this: his handouts draw it in Linux
# Libertine, whose star fills 0.533 x 0.506 em at (0.039, -0.006) em with a 0.61 em
# advance, while DejaVu's star fills 0.767 x 0.728 em in a 0.897 em box - half again
# as large at the same point size, which is corruption on a page, not a look. A
# uniform scale of 0.6955 brings the DejaVu outline to exactly the Libertine box.
# The pencil is left at DejaVu's own metrics: the pages that carry it are set in
# DejaVu Sans, so the substitute is the same design at the same size, and it came
# out pixel-identical in the proof.
GEOMETRY = {
    0x2605: dict(scale=0.6955, x0=0.039, y0=-0.006, advance=0.61),
}

# The faces the fallback chain reaches for a mark the metric-matched faces cannot
# draw. Both are DejaVu subsets: the regular cut is what a Latin run with a mark
# lands on, and the pair is what an Arabic run lands on.
TARGETS = [
    "DejaVuSans-Arabic.ttf",
    "DejaVuSans-Bold-Arabic.ttf",
]


def cmap_of(font):
    codes = set()
    for table in font["cmap"].tables:
        if table.isUnicode():
            codes.update(table.cmap.keys())
    return codes


def add_symbols(target_path, source_font, points):
    dst = TTFont(target_path)
    have = cmap_of(dst)
    missing = [cp for cp in points if cp not in have]
    if not missing:
        print(f"{os.path.basename(target_path)}: already carries all of them")
        return 0
    src_cmap = source_font.getBestCmap()
    src_glyphs = source_font.getGlyphSet()
    dst_glyphs = dst.getGlyphSet()
    order = dst.getGlyphOrder()
    added = []
    for cp in missing:
        src_name = src_cmap.get(cp)
        if src_name is None:
            print(f"  source has no U+{cp:04X}", file=sys.stderr)
            continue
        geometry = GEOMETRY.get(cp)
        pen = TTGlyphPen(dst_glyphs)
        if geometry:
            src_pen = BoundsPen(src_glyphs)
            src_glyphs[src_name].draw(src_pen)
            sx0, sy0, _, _ = src_pen.bounds
            scale = geometry["scale"]
            upem = dst["head"].unitsPerEm
            dx = geometry["x0"] * upem - sx0 * scale
            dy = geometry["y0"] * upem - sy0 * scale
            src_glyphs[src_name].draw(TransformPen(pen, (scale, 0, 0, scale, dx, dy)))
        else:
            src_glyphs[src_name].draw(pen)
        glyph = pen.glyph()
        name = "uni%04X" % cp
        if name in order:
            # A name collision with a glyph that draws something else would
            # silently repoint the cmap at the wrong outline.
            suffix = 1
            while f"{name}.{suffix}" in order:
                suffix += 1
            name = f"{name}.{suffix}"
        order.append(name)
        dst.setGlyphOrder(order)
        dst["glyf"][name] = glyph
        advance, lsb = source_font["hmtx"][src_name]
        if geometry:
            advance = round(geometry["advance"] * dst["head"].unitsPerEm)
        dst["hmtx"][name] = (advance, lsb)
        for table in dst["cmap"].tables:
            if table.isUnicode():
                table.cmap[cp] = name
        added.append((cp, name, advance))
    dst.save(target_path)
    size = os.path.getsize(target_path)
    print(f"{os.path.basename(target_path)}: {len(dst.getGlyphOrder())} glyphs, {size} bytes")
    for cp, name, advance in added:
        print(f"  + U+{cp:04X} {name} advance {advance}")
    return len(added)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--check", action="store_true",
                        help="report coverage and change nothing")
    args = parser.parse_args()
    if not os.path.exists(SOURCE):
        sys.exit(f"source face not found: {SOURCE} (set DEJAVU_SANS)")
    source = TTFont(SOURCE)
    src_codes = cmap_of(source)
    lacking = [f"U+{cp:04X}" for cp in SYMBOLS if cp not in src_codes]
    if lacking:
        sys.exit(f"source face lacks {', '.join(lacking)}")
    if args.check:
        for name in TARGETS:
            path = os.path.join(ASSETS, name)
            codes = cmap_of(TTFont(path, lazy=True))
            miss = [f"U+{cp:04X}" for cp in SYMBOLS if cp not in codes]
            print(f"{name}: {'missing ' + ' '.join(miss) if miss else 'complete'}")
        return
    for name in TARGETS:
        add_symbols(os.path.join(ASSETS, name), source, SYMBOLS)


if __name__ == "__main__":
    main()
