#!/usr/bin/env python3
"""Render the models in kernel/src/models.rs into build/models/.

Reads the generated Rust file itself, so what it shows is what the kernel gets:
quantised positions, stored normals, material indices. Shading is per face and
uses only what the kernel's integer renderer can do (see `shade`).

The light is the boot screen's: one soft white source behind and above the
subject, plus a faint fill from the front, so edges read against black.

  python3 tools/preview_models.py                every model, plus the sheets
  python3 tools/preview_models.py cowl car       only these
  python3 tools/preview_models.py --turn cowl    eight angles of one model

Writes  <name>.png       four angles at 400 px
        <name>_large.png the hero angle at 800 px
        sheet.png        every model, hero angle, 400 px
        icons.png        every model at 64 px, actual size and enlarged 3x
"""
import os
import re
import sys

import numpy as np
from PIL import Image, ImageDraw

SRC, OUT = "kernel/src/models.rs", "build/models"
SS = 3  # supersampling per axis

# Hero view (yaw, pitch) in degrees; the other angles are fixed.
HERO = {"emblem": (-24, 10), "cowl": (-30, 4), "batarang": (-28, 28), "signal": (-38, 8), "grapple": (-24, 14),
        "car": (-40, 16), "gargoyle": (-20, 6), "tower": (-32, 14), "console": (-28, 18), "capsule": (-26, 10)}
VIEWS = [(0, 6), (-90, 6), (-150, 14)]


def load():
    s = open(SRC).read()
    mats = [(int(g, 16), e == "true") for g, e in re.findall(r"grey: (0x\w+), emissive: (\w+)", s)]
    names = re.findall(r'name: "(\w+)",\n        title', s)
    out = {}
    for n in names:
        def arr(kind, w):
            body = re.search(r"static %s_%s: [^=]*= \[\n(.*?)\n\];" % (n.upper(), kind), s, re.S)[1]
            a = np.array(re.findall(r"-?\d+", body), dtype=np.int32)
            return a.reshape(-1, w) if w > 1 else a
        out[n] = (arr("POSITIONS", 3), arr("TRIANGLES", 3), arr("NORMALS", 3), arr("MATERIALS", 1))
    return mats, out


def rotation(yaw, pitch):
    y, p = np.radians([yaw, pitch])
    cy, sy, cp, sp = np.cos(y), np.sin(y), np.cos(p), np.sin(p)
    return np.array([[1, 0, 0], [0, cp, -sp], [0, sp, cp]]) @ np.array([[cy, 0, sy], [0, 1, 0], [-sy, 0, cy]])


unit = lambda v: np.array(v, float) / np.linalg.norm(v)
KEY_L, KEY_R = unit([-0.62, 0.50, -0.60]), unit([0.66, 0.34, -0.67])  # one wide source behind: both edges catch it
TOP = unit([0.0, 0.94, -0.34])
FILL, FILL2 = unit([-0.45, 0.35, 0.82]), unit([0.80, 0.10, 0.59])


def shade(n, view, grey, emissive):
    """Grey level per face: n and view are unit vectors in camera space."""
    if emissive:
        return float(grey)
    d = lambda l: max(0.0, float(n @ l))
    diffuse = 0.14 + 0.80 * d(FILL) + 0.38 * d(FILL2) + 1.05 * d(TOP) + 1.6 * max(d(KEY_L), d(KEY_R))
    graze = 1.0 - max(0.0, float(n @ view))
    rim = 120.0 * max(d(KEY_L), d(KEY_R), 0.6 * d(TOP)) * graze * graze
    x = grey * diffuse + rim
    return x if x < 150 else min(240.0, 150 + (x - 150) * 0.5)  # knee: only lamps reach white


def halo(size):
    """The boot screen's soft light, as a backdrop."""
    y, x = np.mgrid[0:size, 0:size] / size - 0.5
    r = np.exp(-(x * x / 0.13 + y * y / 0.11) * 1.9)
    g = np.random.default_rng(1).random((size, size)) - 0.5
    return np.clip(r * 78 + g * 2, 0, 255).astype(np.float32)


def render(model, mats, yaw, pitch, size, back=None, ss=SS):
    v, t, n, m = model
    R = rotation(yaw, pitch)
    S = size * ss
    p = (v / 16384.0) @ R.T
    nn = n / 127.0 @ R.T
    dist = 4.2
    # Fit the projected bounds to the frame.
    w = 1.0 / (dist - p[:, 2])
    q = p[:, :2] * w[:, None]
    lo, hi = q.min(0), q.max(0)
    k = 0.88 * S / (hi - lo).max()
    sx = (q[:, 0] - (lo[0] + hi[0]) / 2) * k + S / 2
    sy = -(q[:, 1] - (lo[1] + hi[1]) / 2) * k + S / 2
    img = np.zeros((S, S), np.float32)
    cov = np.zeros((S, S), bool)
    zb = np.zeros((S, S), np.float32)
    eye = np.array([0, 0, dist])
    for i, (a, b, c) in enumerate(t):
        ar = (sx[b] - sx[a]) * (sy[c] - sy[a]) - (sy[b] - sy[a]) * (sx[c] - sx[a])
        if ar >= -1e-9:  # y points down on screen: front faces are negative
            continue
        xs, ys = sx[[a, b, c]], sy[[a, b, c]]
        x0, x1 = max(int(np.floor(xs.min())), 0), min(int(np.ceil(xs.max())) + 1, S)
        y0, y1 = max(int(np.floor(ys.min())), 0), min(int(np.ceil(ys.max())) + 1, S)
        if x0 >= x1 or y0 >= y1:
            continue
        X, Y = np.arange(x0, x1) + 0.5, (np.arange(y0, y1) + 0.5)[:, None]
        w0 = ((sx[c] - sx[b]) * (Y - sy[b]) - (sy[c] - sy[b]) * (X - sx[b])) / ar
        w1 = ((sx[a] - sx[c]) * (Y - sy[c]) - (sy[a] - sy[c]) * (X - sx[c])) / ar
        w2 = 1 - w0 - w1
        z = w0 * w[a] + w1 * w[b] + w2 * w[c]  # 1/z is linear on screen
        zz = zb[y0:y1, x0:x1]
        hit = (w0 >= 0) & (w1 >= 0) & (w2 >= 0) & (z > zz)
        if not hit.any():
            continue
        g = mats[m[i]]
        nv = nn[i] / np.linalg.norm(nn[i])
        L = shade(nv, unit(eye - p[[a, b, c]].mean(0)), *g)
        zz[hit] = z[hit]
        img[y0:y1, x0:x1][hit] = L
        cov[y0:y1, x0:x1][hit] = True
    f = lambda a: a.reshape(size, ss, size, ss).mean((1, 3))
    img, cov = f(img), f(cov.astype(np.float32))
    return img + (0 if back is None else back) * (1 - cov), cov


def save(a, name):
    os.makedirs(OUT, exist_ok=True)
    path = "%s/%s.png" % (OUT, name)
    Image.fromarray(np.clip(a, 0, 255).astype(np.uint8)).save(path)
    print(path)


def main():
    mats, models = load()
    args = sys.argv[1:]
    if args and args[0] == "--turn":
        for n in args[1:]:
            h = halo(300)
            v = [render(models[n], mats, y, 8, 300, h, 2)[0] for y in range(0, 360, 45)]
            save(np.vstack([np.hstack(v[:4]), np.hstack(v[4:])]), n + "_turn")
        return
    pick = args or list(models)
    h4, h8 = halo(400), halo(800)
    for n in pick:
        a = [render(models[n], mats, *HERO[n], 400, h4)[0]] + [render(models[n], mats, *w, 400)[0] for w in VIEWS]
        save(np.hstack(a), n)
        save(render(models[n], mats, *HERO[n], 800, h8, 2)[0], n + "_large")
    if args:
        return
    names = list(models)
    tiles = [render(models[n], mats, *HERO[n], 400, h4)[0] for n in names]
    while len(tiles) % 5:
        tiles.append(np.zeros((400, 400)))
    im = Image.fromarray(np.clip(np.vstack([np.hstack(tiles[i:i + 5]) for i in range(0, len(tiles), 5)]), 0, 255).astype(np.uint8))
    d = ImageDraw.Draw(im)
    for i, n in enumerate(names):
        d.text((i % 5 * 400 + 14, i // 5 * 400 + 380), "%s  %d tris" % (n, len(models[n][1])), fill=140)
    os.makedirs(OUT, exist_ok=True)
    im.save(OUT + "/sheet.png")
    print(OUT + "/sheet.png")
    small = np.hstack([render(models[n], mats, *HERO[n], 64, halo(64) * 0.8, 5)[0] for n in names])
    big = small.repeat(3, 0).repeat(3, 1)
    top = np.zeros((64, big.shape[1]))
    top[:, :small.shape[1]] = small
    save(np.vstack([top, big]), "icons")


if __name__ == "__main__":
    main()
