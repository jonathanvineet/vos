#!/usr/bin/env python3
"""Render the system face on the host into build/font/.

Reads the generated kernel/src/glyphs.rs and repeats what kernel/src/font.rs
(`bake_text`, `bake`) and kernel/src/raster.rs do: the same fitting, pen, 3x3
sampling and saturating coverage. If you change either, change this.

  python3 tools/preview_font.py

Writes  text.png     character set, prose, code and a file listing, actual size
        <style>.png  one style, enlarged 3x
        pairs.png    characters that must not be confused, enlarged 6x
"""
import math
import os
import re

import numpy as np
from PIL import Image

SRC, OUT = "kernel/src/glyphs.rs", "build/font"
SS = 3
# docs/UI.md: name -> cap, pen, track
STYLES = {"label": (9, 1.15, 1), "body": (10, 1.2, 1), "input": (12, 1.3, 1), "head": (15, 1.7, 1), "figure": (20, 2.2, 2)}
COAL, FOG, ICE, SIGNAL, VOID = 0x0E, 0x8C, 0xD2, 0xF4, 0


def load():
    s = open(SRC).read()
    lines = lambda t: [[(float(a), float(b)) for a, b in re.findall(r"\((-?[\d.]+), (-?[\d.]+)\)", l)]
                       for l in re.findall(r"&\[(\(.*?\))\]", t)]
    const = lambda n: float(re.search(n + r": f32 = ([\d.]+)", s)[1])
    body = s[s.index("GLYPHS: ["):s.index("/// Shown for")]
    parts = re.split(r"\n    // (?:space|.)\n", body)[1:]
    glyphs = {chr(32 + i): lines(p) for i, p in enumerate(parts)}
    assert len(glyphs) == 95
    glyphs[None] = lines(s[s.index("MISSING: Glyph"):s.index("/// Plainer")])
    plain = {m[1]: lines(m[2]) for m in re.finditer(r"b'(.)' => &\[(.*?)\n        \],", s, re.S)}
    return glyphs, plain, const("X_LINE"), const("DESCENDER")


GLYPHS, PLAIN, X_LINE, DESC = load()
rnd = lambda v: float(int(v + 64.5) - 64)


def fit(line, cap):
    mid, stem, xl, de = rnd(0.30 * cap), rnd(0.22 * cap), rnd(X_LINE * cap), rnd(DESC * cap)

    def fx(x):
        d = x - 0.30
        if abs(d) > 0.22 + 1e-7:
            return mid + math.copysign(stem + (abs(d) - 0.22) * cap, d)
        return mid + d * stem / 0.22

    def fy(y):
        if y < 0:
            return y * cap
        if y < X_LINE:
            return y * xl / X_LINE
        if y < 1:
            return xl + (y - X_LINE) * (cap - xl) / (1 - X_LINE)
        return cap + (y - 1) * (de - cap) / (DESC - 1)
    o = [[fx(x), fy(y)] for x, y in line]
    for i in range(1, len(line)):
        for k in (0, 1):
            if line[i - 1][k] == line[i][k]:
                o[i - 1][k] = o[i][k] = rnd(o[i - 1][k])
    if len(line) <= 6:
        return o
    straight = lambda i: line[i - 1][0] == line[i][0] or line[i - 1][1] == line[i][1]
    keep, last = [o[0]], len(line) - 1
    for i in range(1, last + 1):
        if i == last or straight(i) or straight(i + 1) or math.dist(o[i], keep[-1]) >= 1:
            keep.append(o[i])
    return keep


def scan_add(m, poly):
    h, w = m.shape
    ys = [p[1] for p in poly]
    edges = [(a, b) for a, b in zip(poly, poly[1:] + poly[:1]) if a[1] != b[1]]
    for py in range(max(int(min(ys)), 0), min(math.ceil(max(ys)), h)):
        acc = [0] * w
        for sy in range(SS):
            y = py + (sy + 0.5) / SS
            xs = sorted(a[0] + (y - a[1]) * (b[0] - a[0]) / (b[1] - a[1]) for a, b in edges if (a[1] <= y) != (b[1] <= y))
            for i in range(0, len(xs) - 1, 2):
                for s in range(max(math.ceil(xs[i] * SS), 0), min(math.ceil(xs[i + 1] * SS), w * SS)):
                    acc[s // SS] += 1
        for x, a in enumerate(acc):
            m[py, x] = min(255, m[py, x] + a * 255 // 9)


def bake(lines, cap, pen, text=True):
    """(mask, pad) for one glyph."""
    pad = int(pen / 2 + 1) + 1.5 if text else pen / 2 + 1
    pts = [[(pad + x, pad + y) for x, y in (fit(l, cap) if text else [(a * cap, b * cap) for a, b in l])] for l in lines]
    right, below = (2.5, 1.5) if text else (0, 0)
    low = max([cap] + [y - pad for l in pts for _, y in l])
    m = np.zeros((int(low + pen + 2 + below), int(0.60 * cap + pen + 2 + right)), int)
    r = pen / 2
    for l in pts:
        for i, (x, y) in enumerate(l):
            scan_add(m, [(x + r * math.cos(k * math.tau / 10), y + r * math.sin(k * math.tau / 10)) for k in range(10)])
            if i + 1 < len(l):
                dx, dy = l[i + 1][0] - x, l[i + 1][1] - y
                n = math.hypot(dx, dy)
                if n < 1e-4:
                    continue
                nx, ny = -dy / n * r, dx / n * r
                scan_add(m, [(x + nx, y + ny), (x + dx + nx, y + dy + ny), (x + dx - nx, y + dy - ny), (x - nx, y - ny)])
    return m, pad


class Face:
    def __init__(self, cap, pen, track=1, text=True):
        self.cap, self.track, self.advance = cap, track, int(0.72 * cap)
        self.line = cap * 3 // 2 + 3
        self.masks = {}
        for ch, g in GLYPHS.items():
            if not text:
                g = PLAIN.get(ch, g)
            m, pad = bake(g, cap, pen, text)
            self.masks[ch] = m
        self.bearing = -int(pad)
        self.cell = self.advance + track

    def width(self, s):
        return len(s) * self.cell - self.track

    def draw(self, img, s, x, y, col=ICE):
        for ch in s:
            m = self.masks.get(ch, self.masks[None])
            if ch != " ":
                X, Y = x + self.bearing, y + self.bearing
                a = m * 256 >> 8
                t = img[max(Y, 0):Y + m.shape[0], max(X, 0):X + m.shape[1]]
                a = a[max(-Y, 0):, max(-X, 0):][:t.shape[0], :t.shape[1]]
                t += (col - t) * a >> 8
            x += self.cell
        return x


SAMPLE = [
    ("ABCDEFGHIJKLMNOPQRSTUVWXYZ 0123456789", ICE), ("abcdefghijklmnopqrstuvwxyz .,:;!?'\"`", ICE),
    ("()[]{}<> +-*/=%&|^~ #$@_\\ \u00e9", ICE), ("", 0),
    ("The quick brown fox jumps over a lazy dog. Files you", ICE), ("deleted stay in the bin for 30 days, then they go.", ICE),
    ("Nothing leaves this machine unless you turn that on.", FOG), ("", 0),
    ("fn parse(line: &str) -> Option<[u8; 32]> {", ICE), ("    let mut it = line.split('_'); // skip blanks", ICE),
    ("    if it.count() != 0x1F || !ok { return None; }", ICE), ("    names[i] = format!(\"{}-{}\\n\", id, il1l);", ICE), ("}", ICE), ("", 0),
    ("drwxr-xr-x  jon   4096  21:40  Projects/", ICE), ("-rw-r--r--  jon  18205  09:58  build_log-05S.txt", ICE),
    ("-rw-r--r--  jon    640  19:55  .config~", FOG),
]


def page(style):
    f = Face(*STYLES[style])
    img = np.full((f.line * len(SAMPLE) + 20, f.cell * 53 + 20), COAL, int)
    for i, (s, c) in enumerate(SAMPLE):
        f.draw(img, s, 10, 12 + i * f.line, c)
    return img


def save(img, name, k=1):
    os.makedirs(OUT, exist_ok=True)
    Image.fromarray(img.astype(np.uint8)).resize((img.shape[1] * k, img.shape[0] * k), 0).save("%s/%s.png" % (OUT, name))
    print("%s/%s.png" % (OUT, name))


def main():
    pages = {n: page(n) for n in STYLES}
    for n, p in pages.items():
        save(p, n, 3 if STYLES[n][0] < 15 else 2)
    w = max(p.shape[1] for p in pages.values())
    save(np.vstack([np.pad(pages[n], ((0, 8), (0, w - pages[n].shape[1])), constant_values=COAL) for n in STYLES]), "text")
    rows = ["0Oo 1lI| 5Ss 8B 2Zz `'\"", ".,:; -_~ ()[]{} rn m cl d", "gjpqy a e c o uv vw ij"]
    y, img = 4, np.full((150, 260), COAL, int)
    for n in ("label", "body", "input"):
        f = Face(*STYLES[n])
        for r in rows:
            f.draw(img, r, 6, y, ICE)
            y += f.line - 2
    save(img, "pairs", 6)


if __name__ == "__main__":
    main()
