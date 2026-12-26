#!/usr/bin/env python3
"""Compares page 1 of two PDFs in Poppler, row by row of the damage fixture.

usage: poppler_rows.py before.pdf after.pdf      needs pdftoppm, pdftotext, Pillow
"""
import re, subprocess, sys, tempfile
from PIL import Image, ImageChops

ROWS = {'kerned TJ': 730, 'Tc/Tw spacing': 690, 'gradient': 645, 'CMYK fill': 595,
        'spot colour fill': 545, 'transparency': 490, 'dash': 450, 'clip': 405,
        'tagged text': 355, 'inline image': 285, 'pattern fill': 235, 'form': 165,
        'orange bar': 95}

def render(pdf):
    with tempfile.TemporaryDirectory() as tmp:
        subprocess.run(['pdftoppm', '-r', '72', '-f', '1', '-l', '1', '-singlefile', '-png', pdf, tmp + '/p'],
                       check=True, capture_output=True)
        return Image.open(tmp + '/p.png').convert('RGB')

def words(pdf):
    out = subprocess.run(['pdftotext', '-f', '1', '-l', '1', '-bbox', pdf, '-'], capture_output=True, text=True).stdout
    return [(w, float(x)) for x, w in re.findall(r'<word xMin="([\d.]+)"[^>]*>(.*?)</word>', out)]

before, after = sys.argv[1:]
diff = ImageChops.difference(render(before), render(after))
# x < 330 only: the orange bar lands to the right of that
print('changed rows:', [n for n, y in ROWS.items() if diff.crop((0, 792 - y - 14, 330, 792 - y + 14)).getbbox()])
print('changed box:', diff.getbbox())
old, new = words(before), words(after)
print('words moved or gone:', [w for w in old if w not in new])
