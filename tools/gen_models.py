#!/usr/bin/env python3
"""Generate kernel/src/models.rs -- the low-poly 3D models VOS draws.

Every model is original geometry built from code: closed solids (lofts, lathes,
swept tubes, bevelled plates) placed so that they interpenetrate. Nothing is
traced except the emblem, which reuses the outline already in
kernel/src/emblem.rs.

Conventions: x right, y up, +z towards the viewer; right-handed; triangles wind
counter-clockwise seen from outside.

Each solid is checked on its own, after quantisation, for:
  * indices in range, no degenerate triangles;
  * closed manifold: every directed edge is met exactly once by its reverse;
  * outward winding: positive signed volume, and a ray test on every face so a
    locally folded or self-intersecting patch is caught as well;
and each model for faces of different solids lying in the same plane and
overlapping, which would z-fight. Any failure is fatal: nothing is written.

Deterministic, needs only numpy.

Usage:  python3 tools/gen_models.py [--force]   (--force writes despite errors)
"""
import re
import sys

import numpy as np

OUT = "kernel/src/models.rs"
EMBLEM = "kernel/src/emblem.rs"
ONE = 16384  # fixed-point 1.0: every model fits a sphere of this radius

# (name, grey, emissive). A model stores an index into this table per face.
MATERIALS = [
    ("RUBBER", 0x12, False),
    ("COAL", 0x22, False),
    ("GRAPHITE", 0x36, False),
    ("STEEL", 0x4A, False),
    ("SMOKE", 0x8C, False),
    ("BONE", 0xD2, False),
    ("SCREEN", 0x5C, True),
    ("ARC", 0xF4, True),
]
RUBBER, COAL, GRAPHITE, STEEL, SMOKE, BONE, SCREEN, ARC = range(8)


# --------------------------------------------------------------------------
# Solids
# --------------------------------------------------------------------------
class Part:
    """A list of closed shells: (vertices Nx3, triangles Mx3, materials M)."""

    def __init__(self, shells=()):
        self.shells = list(shells)

    def __add__(self, o):
        return Part(self.shells + o.shells)

    def map(self, f):
        return Part([(f(v.copy()), t, m) for v, t, m in self.shells])

    def move(self, x=0.0, y=0.0, z=0.0):
        return self.map(lambda v: v + np.array([x, y, z]))

    def scale(self, x, y=None, z=None):
        y, z = x if y is None else y, x if z is None else z
        return self.map(lambda v: v * np.array([x, y, z]))

    def rot(self, axis, deg):
        a = np.radians(deg)
        c, s = np.cos(a), np.sin(a)
        m = {
            "x": [[1, 0, 0], [0, c, -s], [0, s, c]],
            "y": [[c, 0, s], [0, 1, 0], [-s, 0, c]],
            "z": [[c, -s, 0], [s, c, 0], [0, 0, 1]],
        }[axis]
        return self.map(lambda v: v @ np.array(m).T)

    def mirror(self):
        """This part plus its reflection in x = 0."""
        return self + self.scale(-1, 1, 1)


def total(parts):
    r = Part()
    for p in parts:
        r = r + p
    return r


def solid(v, t, m):
    v = np.asarray(v, float)
    t = np.asarray(t, int)
    m = np.full(len(t), m) if np.isscalar(m) else np.asarray(m)
    return Part([(v, t, m)])


def newell(p):
    q = np.roll(p, -1, 0)
    n = np.cross(p, q).sum(0)
    return n / (np.linalg.norm(n) + 1e-30)


def earclip(p):
    """Triangulate a simple polygon (Nx2, counter-clockwise), preferring
    well-shaped ears so caps do not fill with slivers."""
    idx = list(range(len(p)))
    out = []

    def cross(a, b, c):
        return (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])

    while len(idx) > 3:
        best, bq = None, -1.0
        pts = p[idx]
        for k in range(len(idx)):
            a, b, c = p[idx[k - 1]], p[idx[k]], p[idx[(k + 1) % len(idx)]]
            ar = cross(a, b, c)
            if ar <= 1e-10:
                continue
            q = ar / (((a - b) ** 2).sum() + ((b - c) ** 2).sum() + ((c - a) ** 2).sum())
            if q <= bq:
                continue
            d = lambda u, w: (w[0] - u[0]) * (pts[:, 1] - u[1]) - (w[1] - u[1]) * (pts[:, 0] - u[0])
            inside = (d(a, b) >= -1e-12) & (d(b, c) >= -1e-12) & (d(c, a) >= -1e-12)
            inside[[k - 1, k, (k + 1) % len(idx)]] = False
            if inside.any():
                continue
            best, bq = k, q
        if best is None:
            raise ValueError("earclip: polygon is not simple")
        out.append((idx[best - 1], idx[best], idx[(best + 1) % len(idx)]))
        idx.pop(best)
    out.append(tuple(idx))
    return out


def cap(ring):
    """Triangles for a roughly planar ring, wound the way the ring runs."""
    n = newell(ring)
    u = np.cross(n, [0, 1, 0] if abs(n[1]) < 0.9 else [1, 0, 0])
    u /= np.linalg.norm(u)
    return earclip(np.stack([ring @ u, ring @ np.cross(n, u)], 1))


def loft(rings, mat, cyclic=False, caps=True):
    """Skin a stack of rings with equal point counts and cap both ends. `mat`
    is a material, or f(band, column) -> material with bands -1 and len for the
    caps. Points that coincide are welded later, so a ring may be a pole."""
    rings = np.asarray(rings, float)
    nr, n = rings.shape[:2]
    f = mat if callable(mat) else (lambda i, j: mat)
    t, m = [], []
    for i in range(nr if cyclic else nr - 1):
        for j in range(n):
            a, b = i * n + j, i * n + (j + 1) % n
            c, d = ((i + 1) % nr) * n + (j + 1) % n, ((i + 1) % nr) * n + j
            # Split the quad along its shorter diagonal.
            V = rings.reshape(-1, 3)
            if np.linalg.norm(V[a] - V[c]) <= np.linalg.norm(V[b] - V[d]) + 1e-9:
                t += [(a, b, c), (a, c, d)]
            else:
                t += [(a, b, d), (b, c, d)]
            m += [f(i, j)] * 2
    if caps and not cyclic:
        if np.ptp(rings[0], 0).max() > 1e-6:
            c = cap(rings[0])
            t += [(a, c_, b) for a, b, c_ in c]
            m += [f(-1, 0)] * len(c)
        if np.ptp(rings[-1], 0).max() > 1e-6:
            c = cap(rings[-1])
            t += [tuple(x + (nr - 1) * n for x in q) for q in c]
            m += [f(nr - 1, 0)] * len(c)
    return solid(rings.reshape(-1, 3), t, m)


def lathe(profile, n, mat, cyclic=False, phase=0.5):
    """Revolve (radius, y) points about the y axis."""
    a = (np.arange(n) + phase) * 2 * np.pi / n
    return loft([[(r * np.sin(x), y, r * np.cos(x)) for x in a] for r, y in profile], mat, cyclic)


def ball(x, y, z, rx, ry, rz, mat, n=12, k=6):
    a = np.linspace(-np.pi / 2, np.pi / 2, k + 1)
    return lathe([(abs(np.cos(q)) if 0 < i < k else 0, np.sin(q)) for i, q in enumerate(a)],
                 n, mat).scale(rx, ry, rz).move(x, y, z)


def frustum(b, t, y0, y1, mat, ch=0.0):
    """Block with half-extents b=(x, z) at y0 and t=(x, z) at y1; `ch` chamfers
    every edge."""
    def ring(hx, hz, y, c):
        if ch == 0:
            return [(hx, y, hz), (hx, y, -hz), (-hx, y, -hz), (-hx, y, hz)]
        return [(hx, y, hz - c), (hx, y, -hz + c), (hx - c, y, -hz), (-hx + c, y, -hz),
                (-hx, y, -hz + c), (-hx, y, hz - c), (-hx + c, y, hz), (hx - c, y, hz)]
    if ch == 0:
        return loft([ring(*b, y0, 0), ring(*t, y1, 0)], mat)
    ch = min(ch, 0.42 * min(*b, *t), 0.42 * (y1 - y0))
    return loft([ring(b[0] - ch, b[1] - ch, y0, ch), ring(*b, y0 + ch, ch),
                 ring(*t, y1 - ch, ch), ring(t[0] - ch, t[1] - ch, y1, ch)], mat)


def slab(cx, cy, cz, w, h, d, mat, ch):
    """A box bevelled on its top and bottom edges only: 28 triangles, not 60."""
    ch = min(ch, 0.42 * h, 0.42 * w, 0.42 * d)
    r = lambda x, z, y: [(x, y, z), (x, y, -z), (-x, y, -z), (-x, y, z)]
    return loft([r(w / 2 - ch, d / 2 - ch, -h / 2), r(w / 2, d / 2, ch - h / 2), r(w / 2, d / 2, h / 2 - ch),
                 r(w / 2 - ch, d / 2 - ch, h / 2)], mat).move(cx, cy, cz)


def box(cx, cy, cz, w, h, d, mat, ch=0.0):
    return frustum((w / 2, d / 2), (w / 2, d / 2), -h / 2, h / 2, mat, ch).move(cx, cy, cz)


def spline(pts, k):
    """Catmull-Rom through the rows of `pts`, k samples per span."""
    p = np.asarray(pts, float)
    q = np.vstack([2 * p[0] - p[1], p, 2 * p[-1] - p[-2]])
    out = []
    for i in range(1, len(q) - 2):
        for s in np.arange(k) / k:
            a, b, c, d = q[i - 1:i + 3]
            out.append(0.5 * (2 * b + (c - a) * s + (2 * a - 5 * b + 4 * c - d) * s**2
                              + (3 * b - a - 3 * c + d) * s**3))
    return np.array(out + [p[-1]])


def tube(path, mat, n=8, up=(0, 1, 0), k=1, cyclic=False):
    """Sweep an ellipse along rows of (x, y, z, r_side, r_up)."""
    p = spline(path, k) if k > 1 else np.asarray(path, float)
    c, r = p[:, :3], p[:, 3:]
    if r.shape[1] == 1:
        r = np.repeat(r, 2, 1)
    tan = (np.roll(c, -1, 0) - np.roll(c, 1, 0)) if cyclic else np.gradient(c, axis=0)
    tan /= np.linalg.norm(tan, axis=1)[:, None]
    a = (np.arange(n) + 0.5) * 2 * np.pi / n
    rings, side0 = [], None
    for ci, ti, (rs, ru) in zip(c, tan, r):
        s = np.cross(ti, up)
        if np.linalg.norm(s) < 0.15 and side0 is not None:
            s = side0 - ti * (side0 @ ti)
        s = s / np.linalg.norm(s)
        if side0 is not None and s @ side0 < 0:
            s = -s
        side0 = s
        u = np.cross(s, ti)
        rings.append([ci + rs * np.cos(x) * s + ru * np.sin(x) * u for x in a])
    return loft(rings, mat, cyclic)


def inset(p, d):
    """Offset a counter-clockwise outline inwards by d, as a shrinking wavefront:
    every edge slides in along its normal, and one that shrinks to nothing is
    dropped so its neighbours meet. Sharp tips therefore run out into a clean
    ridge. Returns one point per input vertex; vertices that merged coincide."""
    n = len(p)
    e = np.roll(p, -1, 0) - p
    e /= np.linalg.norm(e, axis=1)[:, None]
    nrm = np.stack([-e[:, 1], e[:, 0]], 1)
    off = (nrm * p).sum(1)  # edge i lies on nrm[i] . x = off[i], moving at speed 1

    def node(a, b, h):
        """Where edges a and b meet once both have moved in by h."""
        return np.linalg.solve(np.array([nrm[a], nrm[b]]), np.array([off[a] + h, off[b] + h]))

    alive, h = list(range(n)), 0.0
    while True:
        k = len(alive)
        best, at = None, d
        for i in range(k):
            a, b, c = alive[i - 1], alive[i], alive[(i + 1) % k]
            length = [(node(b, c, x) - node(a, b, x)) @ e[b] for x in (0.0, 1.0)]
            rate = length[1] - length[0]
            if rate < -1e-12 and h - 1e-9 <= -length[0] / rate < at:
                best, at = i, -length[0] / rate
        if best is None:
            break
        h = at
        alive.pop(best)
        if len(alive) < 3:
            raise ValueError("inset: bevel is wider than the shape")
    r = np.empty_like(p)
    for i, b in enumerate(alive):
        a = alive[i - 1]
        x, v = node(a, b, d), (a + 1) % n
        while True:
            r[v] = x
            if v == b:
                break
            v = (v + 1) % n
    a, b = r, np.roll(r, -1, 0)
    c = lambda u, v, w: (v[..., 0] - u[..., 0]) * (w[..., 1] - u[..., 1]) - (v[..., 1] - u[..., 1]) * (w[..., 0] - u[..., 0])
    A, B, C, D = a[:, None], b[:, None], a[None], b[None]
    if ((c(A, B, C) * c(A, B, D) < -1e-15) & (c(C, D, A) * c(C, D, B) < -1e-15)).any():
        raise ValueError("inset: bevel splits the shape; make it narrower")
    return r


def ccw(p):
    p = np.asarray(p, float)
    q = np.roll(p, -1, 0)
    return p if (p[:, 0] * q[:, 1] - p[:, 1] * q[:, 0]).sum() > 0 else np.roll(p[::-1], 1, 0)


def plate(outline, half, bevel, rise, mat, edge=None, sym=False):
    """A bevelled slab cut from a 2D outline, lying in the xy plane. `half` is
    half the rim thickness (0 for a knife edge), `rise` how far each face stands
    above the rim, `bevel` the width of the slope. `sym` marks an outline whose
    point 0 lies on x = 0 and whose point i mirrors point -i: its faces are then
    triangulated symmetrically too."""
    p = ccw(outline)
    n = len(p)
    r = inset(p, bevel)
    lay = lambda xy, z: np.column_stack([xy, np.broadcast_to(z, n)])
    # Back to front, so the sides and the front cap wind the same way.
    rings = [lay(r, -half - rise), lay(p, -half)] + ([lay(p, half)] if half > 0 else []) + [lay(r, half + rise)]
    nr = len(rings)
    edge = mat if edge is None else edge
    v, t, m = loft(rings, edge, caps=False).shells[0]
    # Merged vertices are represented by the first of each run.
    def clip(idx):
        idx = [i for k, i in enumerate(idx) if np.abs(r[i] - r[idx[k - 1]]).max() > 1e-7]
        return [tuple(idx[i] for i in q) for q in earclip(r[idx])]
    if sym:
        c = clip(range(n // 2 + 1))
        c += [tuple(-i % n for i in q[::-1]) for q in c]
    else:
        c = clip(range(n))
    t = [tuple(x) for x in t] + [q[::-1] for q in c] + [tuple(x + (nr - 1) * n for x in q) for q in c]
    return solid(v, t, list(m) + [mat] * (2 * len(c)))


def simplify(p, tol):
    """Douglas-Peucker on an open polyline."""
    a, b = p[0], p[-1]
    d = b - a
    dist = np.abs(d[0] * (p[:, 1] - a[1]) - d[1] * (p[:, 0] - a[0])) / (np.linalg.norm(d) + 1e-30)
    k = int(np.argmax(dist))
    if dist[k] <= tol:
        return np.array([a, b])
    return np.vstack([simplify(p[: k + 1], tol)[:-1], simplify(p[k:], tol)])


def arc(cx, cy, r, a0, a1, n, ry=None):
    a = np.radians(np.linspace(a0, a1, n))
    return [(cx + r * np.cos(x), cy + (r if ry is None else ry) * np.sin(x)) for x in a]


def hit_z(part, x, y):
    """Front-most z of `part` along the line through (x, y)."""
    best = -np.inf
    for v, t, _ in part.shells:
        a, b, c = v[t[:, 0]], v[t[:, 1]], v[t[:, 2]]
        den = (b[:, 1] - c[:, 1]) * (a[:, 0] - c[:, 0]) + (c[:, 0] - b[:, 0]) * (a[:, 1] - c[:, 1])
        with np.errstate(all="ignore"):  # edge-on faces divide by zero; `ok` drops them
            u = ((b[:, 1] - c[:, 1]) * (x - c[:, 0]) + (c[:, 0] - b[:, 0]) * (y - c[:, 1])) / den
            w = ((c[:, 1] - a[:, 1]) * (x - c[:, 0]) + (a[:, 0] - c[:, 0]) * (y - c[:, 1])) / den
            ok = (np.abs(den) > 1e-12) & (u >= -1e-6) & (w >= -1e-6) & (u + w <= 1 + 1e-6)
            z = np.where(ok, u * a[:, 2] + w * b[:, 2] + (1 - u - w) * c[:, 2], 0)
        if ok.any():
            best = max(best, z[ok].max())
    return best


# --------------------------------------------------------------------------
# Models
# --------------------------------------------------------------------------
def emblem_outline(tol):
    """The kernel's own emblem outline, width 2, exactly symmetric."""
    src = open(EMBLEM).read()
    asp = float(re.search(r"ASPECT: f32 = ([\d.]+)", src)[1])
    p = np.array([(float(a), float(b)) for a, b in
                  re.findall(r"\((\d\.\d+), (\d\.\d+)\)", src.split("OUTLINE")[-1])])
    p = np.column_stack([(p[:, 0] - 0.5) * 2, (0.5 - p[:, 1]) * 2 / asp])
    # Left half runs from the bottom point up to the notch between the ears.
    left = p[: int(np.argmin(np.abs(p[:, 0]) + (p[:, 1] < 0) * 9)) + 1].copy()
    left[0, 0] = left[-1, 0] = 0
    left = simplify(left, tol)
    return np.vstack([left, (left * [-1, 1])[-2:0:-1]])


def bezier(a, b, c, n):
    t = np.linspace(0, 1, n)[:, None]
    a, b, c = np.array([a, b, c], float)
    return [tuple(x) for x in (1 - t) ** 2 * a + 2 * t * (1 - t) * b + t * t * c]


def m_emblem():
    return plate(emblem_outline(0.0045), 0.055, 0.075, 0.075, COAL, STEEL, sym=True)


def m_batarang():
    half = ([(0.0, 0.27), (0.055, 0.28), (0.10, 0.50), (0.17, 0.30)]
            + bezier((0.17, 0.30), (0.78, 0.58), (1.0, -0.36), 10)[1:]  # leading edge
            + bezier((1.0, -0.36), (0.80, 0.14), (0.56, -0.16), 8)[1:]  # two scallops behind it
            + bezier((0.56, -0.16), (0.36, 0.16), (0.13, -0.22), 6)[1:] + [(0.055, -0.40), (0.0, -0.62)])
    h = np.array(half)
    out = np.vstack([h, (h * [-1, 1])[-2:0:-1]])
    blade = plate(out, 0.0, 0.080, 0.055, GRAPHITE, SMOKE, sym=True)
    hub = lathe([(0, -0.082), (0.075, -0.082), (0.09, -0.100), (0.12, -0.100), (0.15, -0.070), (0.15, 0.070), (0.12, 0.100),
                 (0.09, 0.100), (0.075, 0.082), (0, 0.082)], 14,
                lambda i, j: BONE if i in (2, 6) else COAL if i in (0, 1, 7, 8) else STEEL)
    return blade + hub.rot("x", 90).move(0, 0.06, 0)


def m_signal():
    n = 20
    prof = [(0, -0.66), (0.20, -0.66), (0.26, -0.60), (0.26, -0.50), (0.42, -0.46)]
    mats = [STEEL, STEEL, STEEL, GRAPHITE]
    for k in range(3):  # cooling fins
        y, r = -0.46 + k * 0.125, 0.42 + k * 0.078
        prof += [(r + 0.075, y + 0.012), (r + 0.075, y + 0.040), (r + 0.045, y + 0.052), (r + 0.078, y + 0.125)]
        mats += [STEEL, SMOKE, STEEL, COAL]
    prof += [(0.70, -0.05), (0.72, 0.34), (0.80, 0.36), (0.82, 0.40), (0.82, 0.50), (0.79, 0.53), (0.71, 0.53),
             (0.69, 0.44), (0, 0.48)]
    mats += [GRAPHITE, GRAPHITE, STEEL, SMOKE, SMOKE, BONE, STEEL, COAL, ARC]
    drum = lathe(prof, n, lambda i, j: mats[min(max(i, 0), len(mats) - 1)])
    bolts = total([box(0.81 * np.sin(a), 0.45, 0.81 * np.cos(a), 0.07, 0.05, 0.07, STEEL)
                   for a in np.arange(8) * np.pi / 4])
    bat = plate(emblem_outline(0.03) * 0.60, 0.012, 0.03, 0.012, RUBBER, RUBBER, sym=True).move(0, 0.03, 0.565)
    struts = total([box(s * 0.64, 0.045, 0.54, 0.18, 0.022, 0.022, RUBBER) for s in (-1, 1)])
    head = (drum + bolts).rot("x", 90) + bat + struts
    trunnion = lathe([(0, 0.66), (0.16, 0.66), (0.16, 0.99), (0.13, 1.02), (0, 1.02)], 10,
                     lambda i, j: BONE if i >= 3 else STEEL).rot("z", -90)
    head = (head + trunnion.mirror()).rot("x", -24)
    arm = plate([(-0.13, 0.06), (-0.10, 0.13), (0.10, 0.13), (0.13, 0.06), (0.15, -0.35), (0.30, -0.95),
                 (0.30, -1.06), (-0.30, -1.06), (-0.30, -0.95), (-0.15, -0.35)], 0.035, 0.03, 0.02, STEEL, SMOKE)
    yoke = arm.rot("y", 90).move(0.90).mirror() + box(0, -1.03, 0, 1.92, 0.14, 0.50, STEEL, 0.03)
    base = (lathe([(0, -1.20), (0.50, -1.20), (0.50, -1.08), (0.46, -1.04), (0, -1.04)], 16, STEEL)
            + lathe([(0, -1.34), (0.80, -1.34), (0.84, -1.30), (0.84, -1.20), (0.78, -1.15), (0, -1.15)], 16,
                    lambda i, j: SMOKE if i == 3 else GRAPHITE)
            + lathe([(0, -1.52), (1.08, -1.52), (1.12, -1.48), (1.12, -1.37), (1.05, -1.31), (0, -1.31)], 16,
                    lambda i, j: STEEL if i == 3 else COAL))
    return head + yoke + base


def m_grapple():
    # Side-on in the xy plane, muzzle towards +x.
    frame = plate([(-0.62, 0.30), (-0.55, 0.36), (0.38, 0.36), (0.52, 0.27), (0.52, 0.06), (0.40, 0.00), (0.10, 0.00),
                   (0.02, -0.06), (-0.26, -0.06), (-0.44, 0.02), (-0.70, 0.05), (-0.74, 0.12)],
                  0.10, 0.045, 0.035, STEEL, SMOKE)
    grip = plate([(-0.24, 0.06), (-0.225, -0.10), (-0.27, -0.22), (-0.29, -0.34), (-0.35, -0.46), (-0.38, -0.66), (-0.42, -0.74),
                  (-0.72, -0.70), (-0.74, -0.63), (-0.62, -0.24), (-0.56, 0.06)], 0.075, 0.045, 0.035, COAL, GRAPHITE)
    grooves = total([slab(-0.43 - 0.034 * k, -0.18 - 0.10 * k, 0, 0.20, 0.028, 0.252, STEEL, 0.008)
                     for k in range(5)])
    guard = tube([(-0.20, -0.02, 0, 0.032, 0.022), (-0.215, -0.20, 0, 0.032, 0.022), (-0.16, -0.31, 0, 0.032, 0.022),
                  (-0.02, -0.33, 0, 0.032, 0.022), (0.09, -0.26, 0, 0.032, 0.022), (0.13, -0.12, 0, 0.032, 0.022),
                  (0.14, 0.04, 0, 0.032, 0.022)], STEEL, 6, up=(0, 0, 1))
    trigger = tube([(-0.06, 0.02, 0, 0.026, 0.026), (-0.075, -0.09, 0, 0.026, 0.022), (-0.05, -0.17, 0, 0.026, 0.018),
                    (-0.01, -0.22, 0, 0.024, 0.012)], SMOKE, 6, up=(0, 0, 1))
    reel = lathe([(0, -0.215), (0.13, -0.215), (0.16, -0.19), (0.235, -0.185), (0.25, -0.17), (0.25, 0.17), (0.235, 0.185),
                  (0.16, 0.19), (0.13, 0.215), (0.05, 0.215), (0.035, 0.19), (0, 0.19)], 14,
                 lambda i, j: {0: SMOKE, 8: SMOKE, 9: STEEL, 10: COAL, 2: STEEL, 6: STEEL}.get(i, COAL))
    reel = reel.rot("x", 90).move(-0.36, 0.20, 0)
    studs = total([box(0, 0, 0.19 * s, 0.036, 0.036, 0.03, BONE).move(-0.36 + 0.197 * np.cos(a), 0.20 + 0.197 * np.sin(a), 0)
                   for s in (1, -1) for a in np.arange(6) * np.pi / 3 + 0.3])
    bp, bm = [(0, 0.40), (0.13, 0.40), (0.15, 0.43)], [STEEL, STEEL, GRAPHITE]
    for k in range(2):  # recoil fins on the barrel
        y = 0.62 + 0.14 * k
        bp += [(0.15, y), (0.175, y + 0.01), (0.175, y + 0.045), (0.15, y + 0.055)]
        bm += [STEEL, SMOKE, STEEL, GRAPHITE]
    bp += [(0.15, 0.98), (0.19, 1.0), (0.19, 1.09), (0.17, 1.11), (0.09, 1.11), (0.08, 1.06), (0, 1.06)]
    bm += [STEEL, STEEL, BONE, SMOKE, COAL, COAL, COAL]
    barrel = lathe(bp, 12, lambda i, j: bm[max(0, min(i, len(bm) - 1))]).rot("z", -90).move(0, 0.18, 0)
    rail = box(0.06, 0.385, 0, 0.66, 0.05, 0.09, STEEL, 0.012) + total(
        [box(-0.20 + 0.10 * k, 0.415, 0, 0.045, 0.04, 0.11, SMOKE) for k in range(6)])
    hook = lathe([(0, 1.00), (0.045, 1.00), (0.045, 1.20), (0.085, 1.22), (0.10, 1.25), (0.10, 1.33), (0.07, 1.37),
                  (0.05, 1.50), (0.075, 1.53), (0, 1.80)], 10,
                 lambda i, j: {4: SMOKE, 7: BONE, 8: BONE}.get(i, STEEL)).rot("z", -90)
    claw = plate([(1.24, 0.05), (1.34, 0.05), (1.44, 0.16), (1.47, 0.27), (1.44, 0.38), (1.34, 0.47), (1.14, 0.52),
                  (1.28, 0.41), (1.34, 0.32), (1.345, 0.24), (1.31, 0.16)], 0.018, 0.028, 0.018, SMOKE, BONE)
    claws = total([claw.rot("x", a) for a in (0, 90, 180, 270)])
    return frame + grip + grooves + guard + trigger + reel + studs + barrel + rail + (hook + claws).move(0, 0.18, 0)


def m_car():
    L = 2.35
    wheel_r = 0.40
    wz, wzr = 1.36, -1.34  # front and rear axle

    def arch(z, r=0.48):  # wheel opening, cut into the sill from below
        return arc(z, 0.40, r, -28, 208, 9)

    # Pods: a side profile, extruded and bevelled. In (z, y).
    prof = ([(L - 0.06, 0.24), (L, 0.34), (L - 0.03, 0.50), (1.98, 0.70), (1.70, 0.90), (1.36, 0.99), (0.98, 0.93),
             (0.60, 0.80), (0.10, 0.73), (-0.40, 0.76), (-0.86, 0.95), (-1.30, 1.09), (-1.78, 1.05), (-2.12, 0.92),
             (-2.30, 0.74), (-2.24, 0.42), (-2.10, 0.24)]
            + [(z, y) for z, y in arch(wzr)[::-1]] + [(-0.70, 0.19), (0.66, 0.19)] + [(z, y) for z, y in arch(wz)[::-1]])
    pod = plate(prof, 0.19, 0.050, 0.055, GRAPHITE, STEEL)
    # plate lies in (z, y) -> stand it up along x
    stand = lambda p: p.map(lambda v: np.column_stack([v[:, 2], v[:, 1], v[:, 0]]))
    pod = stand(pod).move(0.78)
    skirt = slab(0.985, 0.33, 0.0, 0.12, 0.12, 1.20, STEEL, 0.03)

    def wheel(z):
        tyre = lathe([(0, -0.17), (wheel_r - .04, -0.17), (wheel_r, -0.12), (wheel_r, 0.12), (0.36, 0.17), (0.25, 0.17),
                      (0.22, 0.10), (0.09, 0.13), (0.07, 0.18), (0, 0.18)], 12,
                     lambda i, j: {4: COAL, 5: SMOKE, 6: STEEL if j % 3 else COAL, 7: BONE, 8: SMOKE}.get(i, RUBBER))
        return tyre.rot("z", -90).move(0.82, wheel_r, z)

    # Hull between the pods, lofted nose to tail. Half sections, bottom to top.
    def sec(z, ws, ys):
        h = [(w, y) for w, y in zip(ws, ys)]
        return [(x, y, z) for x, y in h] + [(-x, y, z) for x, y in h[::-1]]
    hull = loft([
        sec(2.44, (.22, .30, .30, .20, .07), (.30, .34, .50, .57, .60)),
        sec(2.30, (.40, .50, .50, .34, .09), (.20, .27, .58, .68, .72)),
        sec(1.70, (.50, .66, .66, .42, .10), (.17, .24, .72, .84, .89)),
        sec(0.85, (.56, .70, .72, .50, .10), (.17, .24, .78, .93, .98)),
        sec(0.10, (.56, .70, .74, .58, .10), (.17, .24, .72, .92, .96)),
        sec(-0.9, (.56, .70, .74, .56, .10), (.17, .24, .84, .98, 1.02)),
        sec(-1.7, (.52, .66, .70, .46, .10), (.19, .26, .82, .96, 1.00)),
        sec(-2.25, (.44, .56, .58, .38, .09), (.26, .34, .70, .80, .84)),
        sec(-2.38, (.34, .46, .48, .30, .08), (.34, .40, .62, .70, .73)),
    ], lambda i, j: STEEL if j == 4 else GRAPHITE)
    # Cabin: armoured shell with the glass as its own faces.
    cab = loft([
        sec(0.62, (.50, .50, .36, .12, .04), (.80, .86, .93, .95, .955)),
        sec(0.06, (.58, .60, .44, .16, .05), (.80, .90, 1.27, 1.32, 1.335)),
        sec(-0.42, (.60, .62, .45, .17, .05), (.80, .92, 1.36, 1.41, 1.43)),
        sec(-0.86, (.58, .59, .42, .16, .05), (.80, .94, 1.31, 1.36, 1.38)),
        sec(-1.62, (.40, .42, .28, .11, .04), (.80, .92, 1.06, 1.09, 1.10)),
    ], lambda i, j: (RUBBER if (i in (0, 1, 2) and j in (1, 7)) or (i == 0 and j in (2, 3, 5, 6)) else STEEL))
    fin = plate([(-0.70, 0.90), (-1.12, 1.10), (-1.60, 1.36), (-2.10, 1.62), (-2.62, 1.82), (-2.50, 1.62), (-2.46, 1.42), (-2.50, 1.26),
                 (-2.32, 1.18), (-2.22, 1.04), (-2.20, 0.84), (-1.5, 0.84)], 0.04, 0.05, 0.03, STEEL, SMOKE)
    fin = stand(fin).map(lambda v: v + np.column_stack([(v[:, 1] - 0.9) * 0.20, 0 * v[:, 1], 0 * v[:, 1]])).move(0.80)
    grille = total([slab(0.083 * k, 0.455, 2.425 - 0.010 * abs(k), 0.040, 0.30 - 0.035 * abs(k), 0.12, BONE if k == 0 else SMOKE, 0.012)
                    for k in range(-3, 4)])
    lamp = plate([(0.62, 0.555), (0.91, 0.625), (0.945, 0.585), (0.90, 0.525), (0.66, 0.505)], 0.03, 0.015, 0.012, ARC, ARC)
    lamp = lamp.map(lambda v: np.column_stack([v[:, 0], v[:, 1], v[:, 2] + 2.235 - (v[:, 0] - 0.62) * 0.05]))
    bumper = plate([(0.16, 0.20), (0.62, 0.16), (1.0, 0.20), (1.02, 0.30), (0.62, 0.29), (0.16, 0.33)], 0.05, 0.02, 0.02, SMOKE, STEEL)
    bumper = bumper.move(0, 0.02, 2.36)
    tail = plate([(0.62, 0.60), (0.94, 0.64), (0.94, 0.58), (0.62, 0.54)], 0.02, 0.01, 0.01, ARC, ARC).move(0, 0.05, -2.27)
    pipe = lathe([(0, 0), (0.095, 0), (0.095, 0.26), (0.085, 0.28), (0.065, 0.28), (0.06, 0.20), (0, 0.20)], 8,
                 lambda i, j: {2: BONE, 3: BONE, 4: COAL, 5: RUBBER}.get(i, STEEL)).rot("x", -90)
    pipes = pipe.move(0.12, 0.535, -2.22) + pipe.move(0.33, 0.535, -2.20)
    top = hull.rot("x", 90)  # looking down on the hull, to seat the louvres
    vents = total([slab(0, 0, 0, 0.24, 0.06, 0.06, COAL, 0.014).rot("z", -14).move(0.27, hit_z(top, 0.27, -z) + 0.008, z)
                   for z in (1.50, 1.36, 1.22, 1.08)])
    side = pod + skirt + wheel(wz) + wheel(wzr) + fin + lamp + bumper + tail + pipes + vents
    return hull + cab + grille + side.mirror()


def m_gargoyle():
    ledge = (box(0, -1.16, -0.10, 1.70, 0.20, 1.60, GRAPHITE, 0.035) + box(0, -1.38, -0.14, 1.46, 0.30, 1.36, GRAPHITE, 0.03)
             + box(0, -1.60, -0.18, 1.62, 0.20, 1.50, GRAPHITE, 0.03)
             + total([box(s * 0.36, -1.38, 0.545, 0.10, 0.24, 0.10, STEEL, 0.015) for s in (-1, 0, 1)]))
    # Hunched trunk, hips to neck.
    trunk = tube([(0, -0.86, -0.52, .16, .14), (0, -0.74, -0.52, .34, .30), (0, -0.42, -0.50, .37, .33), (0, -0.05, -0.34, .38, .32),
                  (0, 0.27, -0.06, .42, .32), (0, 0.44, 0.16, .33, .27), (0, 0.52, 0.36, .20, .20)], STEEL, 10, up=(0, 0, 1), k=2)
    ridge = total([plate([(-0.09, 0), (0.09, 0), (0.0, 0.20)], 0.012, 0.03, 0.025, SMOKE).rot("y", 90).rot("x", a).move(0, y, z)
                   for y, z, a in ((-0.42, -0.80, -90), (-0.12, -0.63, -62), (0.15, -0.42, -48), (0.40, -0.17, -36))])
    # Limbs, right side.
    thigh = tube([(0.20, -0.62, -0.42, .20, .22), (0.40, -0.42, -0.14, .24, .26), (0.58, -0.22, 0.12, .17, .18), (0.62, -0.20, 0.20, .10, .11)],
                 STEEL, 8, k=2)
    shin = tube([(0.61, -0.20, 0.16, .13, .13), (0.62, -0.46, 0.06, .13, .14), (0.60, -0.78, 0.10, .085, .09), (0.60, -0.96, 0.18, .10, .10)],
                STEEL, 7, up=(0, 0, 1), k=2)
    foot = total([tube([(0.60 + 0.03 * d, -0.99, 0.14, .07, .07), (0.60 + 0.09 * d, -0.985, 0.42, .06, .065), (0.60 + 0.12 * d, -1.0, 0.62, .055, .055),
                        (0.60 + 0.13 * d, -1.06, 0.76, .03, .035), (0.60 + 0.13 * d, -1.17, 0.80, .006, .006)],
                       lambda i, j: BONE if i >= 3 else STEEL, 5) for d in (-1, 0, 1)])
    arm = tube([(0.24, 0.30, -0.02, .15, .16), (0.42, 0.27, 0.06, .19, .20), (0.52, 0.02, 0.18, .14, .15), (0.46, -0.24, 0.36, .11, .12),
                (0.33, -0.55, 0.50, .11, .11), (0.25, -0.86, 0.56, .075, .075), (0.24, -0.98, 0.58, .085, .08)], STEEL, 7, up=(0, 0, 1), k=2)
    hand = total([tube([(0.24 + 0.03 * d, -0.99, 0.54, .05, .05), (0.24 + 0.065 * d, -0.99, 0.68, .045, .05), (0.24 + 0.075 * d, -1.07, 0.765, .03, .035),
                        (0.24 + 0.075 * d, -1.18, 0.79, .006, .006)], lambda i, j: BONE if i >= 2 else STEEL, 5) for d in (-1, 0, 1)])
    # Wing: raised, half open, scalloped along the bottom.
    wing = plate([(0.02, 0.02), (0.16, 0.40), (0.20, 0.86), (0.30, 1.22), (0.40, 1.06), (0.62, 0.92), (0.90, 0.66), (1.10, 0.30), (1.22, -0.16),
                  (1.02, 0.06), (0.86, 0.06), (0.78, -0.42), (0.62, -0.14), (0.50, -0.16), (0.40, -0.62), (0.24, -0.28), (0.06, -0.24)],
                 0.012, 0.035, 0.010, GRAPHITE, STEEL)
    bones = total([tube([(*a, d, .058, .058), (*b, d, .048, .048), (*c, 0, .024, .024)], SMOKE, 4, up=(0, 0, 1)) for d, a, b, c in (
        (0, (0.06, 0.0), (0.21, 0.55), (0.30, 1.27)), (.007, (0.20, 0.84), (0.78, 0.62), (1.20, -0.10)),
        (-.007, (0.20, 0.82), (0.58, 0.32), (0.775, -0.36)), (.014, (0.19, 0.76), (0.36, 0.12), (0.40, -0.56)))])
    wing = (wing + bones).scale(0.92).rot("y", 28).rot("x", -10).move(0.16, 0.16, -0.34)
    side = thigh + shin + foot + arm + hand + wing
    # Head: a lofted muzzle, (z, centre y, half width, up, down).
    def ring(z, y, w, u, d):
        s = [(0, u), (.62 * w, .84 * u), (w, .25 * u), (.95 * w, -.35 * d), (.55 * w, -.9 * d), (0, -d)]
        return [(a, y + b, z) for a, b in s] + [(-a, y + b, z) for a, b in s[-2:0:-1]]
    skull = loft([ring(0.14, 0.62, .10, .10, .12), ring(0.24, 0.64, .23, .21, .22), ring(0.42, 0.65, .27, .24, .22), ring(0.58, 0.64, .25, .20, .17),
                  ring(0.63, 0.61, .20, .10, .12), ring(0.80, 0.58, .145, .075, .09), ring(0.93, 0.555, .12, .075, .07), ring(0.98, 0.54, .07, .04, .05)], STEEL)
    jaw = loft([ring(0.34, 0.44, .15, .10, .07), ring(0.56, 0.39, .155, .055, .07), ring(0.76, 0.35, .115, .045, .055), ring(0.87, 0.345, .06, .035, .04)], STEEL)
    fang = total([lathe([(0, 0), (.026, 0), (0, y)], 4, BONE).move(x, a, z) for x, a, z, y in ((.085, .50, .90, -.12), (.07, .375, .80, .10), (.12, .52, .74, -.07))])
    brow = tube([(0.02, 0.735, 0.655, .05, .035), (0.13, 0.755, 0.645, .055, .045), (0.25, 0.83, 0.54, .045, .04)], SMOKE, 6)
    eye = ball(0.125, 0.685, 0.625, 0.045, 0.026, 0.035, ARC, 6, 4)
    horn = tube([(0.13, 0.80, 0.46, .075, .075), (0.23, 0.98, 0.36, .068, .068), (0.33, 1.10, 0.18, .05, .05), (0.38, 1.13, -0.02, .028, .028), (0.37, 1.10, -0.18, .004, .004)],
                SMOKE, 6, k=2)
    ear = plate([(0, 0), (0.10, 0.12), (0.34, 0.17), (0.16, -0.04), (0.04, -0.12)], 0.012, 0.03, 0.02, STEEL).rot("y", 30).move(0.22, 0.64, 0.36)
    head = skull + jaw + (fang + brow + eye + horn + ear).mirror()
    tail = tube([(0, -0.80, -0.70, .10, .10), (0.22, -0.98, -0.82, .085, .085), (0.60, -0.99, -0.66, .065, .065), (0.80, -0.99, -0.30, .05, .05), (0.92, -1.10, -0.05, .04, .04),
                 (0.92, -1.36, 0.04, .03, .03)], STEEL, 5, k=2)
    spade = plate([(0, 0.05), (0.09, -0.06), (0, -0.24), (-0.09, -0.06)], 0.01, 0.03, 0.02, SMOKE).rot("y", 70).move(0.92, -1.34, 0.04)
    return ledge + trunk + ridge + side.mirror() + head + tail + spade


def m_tower():
    parts = [box(0, -2.03, 0, 1.36, 0.16, 1.36, GRAPHITE), box(0, -1.915, 0, 1.24, 0.11, 1.24, STEEL)]
    four = lambda p: total([p.rot("y", 90 * k) for k in range(4)])
    # (half width, bottom, top, bays per face). Each tier is two crossed blocks,
    # which notches the corners all the way up.
    tiers = [(0.56, -1.90, -1.22, 5), (0.45, -1.26, 0.06, 4), (0.34, 0.02, 1.02, 3), (0.235, 0.98, 1.52, 3)]
    for ti, (w, y0, y1, n) in enumerate(tiers):
        c = 0.17 * w  # corner notch
        parts += [frustum((w, w - c), (w, w - c), y0, y1, COAL), frustum((w - c, w), (w - c, w), y0 + 0.01, y1 - 0.012, COAL)]
        span = 2 * (w - c)
        gap = span / n
        for k in range(n + 1):  # piers, stepping up to the middle of the face
            x = -span / 2 + gap * k
            mid = 1 - abs(2 * k - n) / n
            top = y1 + 0.03 + 0.17 * w / 0.56 * mid
            parts.append(four(frustum((0.021, 0.030), (0.013, 0.0165), y0 + 0.03, top, STEEL).move(x * 0.94, 0, w)))
        rows_ = max(2, int((y1 - y0) / 0.17))
        for f in range(4):
            for k in range(n):
                for r in range(rows_):
                    h = (k * 5 + f * 3 + r * 4 + ti * 2 + (k * r + f) % 4 * 3) % 11
                    if h not in (1, 5, 6, 9) or (ti == 0 and f == 0 and abs(k - 2) < 2 and r < 3):
                        continue
                    x = -span / 2 + gap * (k + 0.5)
                    y = y0 + 0.11 + (y1 - y0 - 0.20) * (r + 0.5) / rows_
                    parts.append(box(x, y, w, gap - 0.085, 0.10, 0.018, ARC if h == 5 else SCREEN).rot("y", 90 * f))
    # Entrance: a stepped portal with a lit doorway.
    parts += [box(0, -1.69 - 0.05 * k, 0.575 + 0.02 * k, 0.24 + 0.11 * k, 0.46 - 0.12 * k, 0.07 + 0.004 * k, STEEL if k != 1 else SMOKE) for k in range(3)]
    parts.append(box(0, -1.78, 0.650, 0.13, 0.15, 0.03, ARC))
    # Crown: lit lantern, four swept wings on the diagonals, spire.
    parts.append(frustum((0.150, 0.150), (0.125, 0.125), 1.50, 1.84, ARC))
    parts.append(four(frustum((0.022, 0.022), (0.017, 0.017), 1.47, 1.86, STEEL).move(0.138, 0, 0.138)))
    parts.append(four(total([frustum((0.014, 0.018), (0.011, 0.014), 1.475, 1.855, STEEL).move(x, 0, 0.142) for x in (-0.045, 0.045)])))
    parts.append(frustum((0.190, 0.190), (0.150, 0.150), 1.83, 1.90, SMOKE))
    parts.append(frustum((0.118, 0.118), (0.060, 0.060), 1.89, 2.10, STEEL))
    parts.append(frustum((0.078, 0.078), (0.066, 0.066), 2.09, 2.13, SMOKE))
    parts.append(lathe([(0, 2.10), (0.040, 2.10), (0.026, 2.32), (0, 2.80)], 6, BONE))
    fin = plate([(0.14, 1.44), (0.31, 1.44), (0.36, 1.62), (0.47, 2.00), (0.33, 1.84), (0.27, 1.82), (0.14, 2.02)], 0.018, 0.03, 0.02, STEEL, SMOKE)
    parts.append(four(fin.rot("y", 45)))
    return total(parts)


def m_console():
    parts = []
    # Two-step dais, cut as an octagon.
    def octagon(r, y0, y1, mat, top):
        return lathe([(0, y0), (r, y0), (r, y1 - 0.03), (r - 0.03, y1), (0, y1)], 8, lambda i, j: top if i == 2 else mat)
    parts += [octagon(1.95, -1.12, -0.98, COAL, STEEL).scale(1, 1, 0.72), octagon(1.68, -1.00, -0.86, GRAPHITE, GRAPHITE).scale(1, 1, 0.70)]
    # Desk: one section swept round an arc centred in front of the operator.
    C, segs = 1.02, 8
    sect = [(1.02, -0.90), (1.44, -0.90), (1.44, -0.12), (1.36, -0.06), (1.26, -0.08), (0.80, -0.26), (0.77, -0.30), (0.80, -0.36), (0.98, -0.42), (0.98, -0.80)]
    ang = np.radians(np.linspace(-66, 66, segs + 1))
    P = lambda r, y, a: (r * np.sin(a), y, C - r * np.cos(a))
    parts.append(loft([[P(r, y, a) for r, y in sect] for a in ang],
                      lambda i, j: {4: GRAPHITE, 5: BONE, 6: SMOKE, 3: STEEL, 7: STEEL}.get(j, COAL)))
    # Keys and dials on the slope.
    for i in range(segs):
        for k in range(3):
            for row in range(2):
                a = (ang[i] + ang[i + 1]) / 2 + (k - 1) * 0.082
                r = 0.92 + row * 0.115
                y = -0.26 + (r - 0.80) * 0.18 / 0.46
                h = (i * 5 + k * 3 + row * 7) % 9
                m = ARC if h == 0 else SCREEN if h in (4, 7) else SMOKE
                key = box(0, 0, 0, 0.052, 0.05, 0.07, m).rot("x", 21.4)
                parts.append(key.rot("y", -np.degrees(a)).move(*P(r, y + 0.012, a)))
    # Screens.
    def screen(w, h, seed, kind):
        s = [slab(0, 0, 0, w, h, 0.09, STEEL, 0.022), box(0, 0, 0.022, w - 0.09, h - 0.09, 0.06, RUBBER)]
        z = 0.054
        iw, ih = w - 0.17, h - 0.17
        if kind == "bars":
            n = 9
            for k in range(n):
                v = 0.25 + 0.7 * ((k * 37 + seed * 13) % 17) / 17
                s.append(box(-iw / 2 + iw * (k + 0.5) / n, -ih / 2 + ih * v / 2, z, iw / n * 0.55, ih * v, 0.012, ARC if k == seed % n else SCREEN))
        elif kind == "text":
            for k in range(6):
                v = 0.35 + 0.6 * ((k * 29 + seed * 11) % 13) / 13
                s.append(box(-iw / 2 + iw * v / 2, ih / 2 - ih * (k + 0.5) / 6, z, iw * v, ih * 0.065, 0.012, ARC if k == 0 else SCREEN))
        elif kind == "bat":
            s.append(plate(emblem_outline(0.03) * (iw * 0.40), 0.006, 0.03, 0.006, ARC, ARC, sym=True).move(0, 0.02, z + 0.004))
            s += [box(sx * iw / 2, sy * ih / 2, z, 0.10, 0.016, 0.012, SCREEN) for sx in (-1, 1) for sy in (-1, 1)]
        return total(s)
    parts.append(screen(1.30, 0.80, 3, "bat").move(0, 0.52, -0.40))
    for s in (-1, 1):
        parts.append(screen(0.74, 0.80, 2 + s, "bars").rot("y", -s * 32).move(s * 1.01, 0.52, -0.205))
        parts.append(screen(0.62, 0.42, 5 + s, "text").rot("x", 10).rot("y", -s * 12).move(s * 0.345, 1.185, -0.36))
        parts.append(screen(0.56, 0.42, 8 + s, "text").rot("x", 10).rot("y", -s * 38).move(s * 0.94, 1.175, -0.165))
    # The mast that carries them rises into two points.
    right = [(0.44, -0.95), (0.44, 0.2), (0.60, 1.10), (0.70, 1.78), (0.44, 1.52), (0.10, 1.46)]
    fin = plate(right + [(-x, y) for x, y in right[::-1]], 0.05, 0.05, 0.03, COAL, STEEL)
    parts.append(fin.move(0, 0, -0.56))
    parts += [tube([(s * 0.25, y, -0.56, .035, .05), (s * 0.62, y, -0.46, .035, .05), (s * 1.0, y, z, .035, .05)], GRAPHITE, 4)
              for s in (-1, 1) for y, z in ((0.52, -0.23), (1.17, -0.19))]
    return total(parts)


def m_capsule():
    prof = [(0, -0.92), (0.17, -0.92), (0.27, -0.86), (0.30, -0.78), (0.30, -0.60)]
    mat = [SMOKE, SMOKE, STEEL, STEEL]
    for y in (-0.60,):
        prof += [(0.335, y + 0.015), (0.335, y + 0.06), (0.30, y + 0.075), (0.30, y + 0.10)]
        mat += [SMOKE, STEEL, SMOKE, GRAPHITE]
    prof += [(0.30, -0.36), (0.262, -0.34), (0.262, 0.30), (0.30, 0.32), (0.30, 0.42), (0.345, 0.44), (0.345, 0.64), (0.30, 0.68), (0.30, 0.72), (0.24, 0.82), (0.13, 0.87),
             (0.10, 0.87), (0.10, 0.93), (0.07, 0.96), (0, 0.96)]
    mat += [STEEL, SCREEN, STEEL, STEEL, BONE, GRAPHITE, BONE, STEEL, STEEL, SMOKE, SMOKE, STEEL, BONE, BONE, BONE]
    n = 18
    # The window glows through slots between its struts.
    body = lathe(prof, n, lambda i, j: ARC if i == 10 and j % 3 == 1 else mat[max(0, min(i, len(mat) - 1))])
    glow = total([box(0.262 * np.sin(a), 0.01, 0.262 * np.cos(a), 0.05, 0.66, 0.05, STEEL) for a in np.arange(6) * np.pi / 3])
    grip = total([box(0, 0.54, 0.347, 0.045, 0.15, 0.03, SMOKE).rot("y", 360 * k / 9) for k in range(9)])
    cap = body + glow + grip
    # A curved length of belt behind it, with a clasp round the waist.
    R, segs = 1.9, 8
    ang = np.radians(np.linspace(-34, 34, segs + 1))
    zc = -R - 0.36
    def strap(y0, y1, r0, r1, a, m, c=0.02):
        s = [(r0, y0 + c), (r0, y1 - c), (r0 + c, y1), (r1 - c, y1), (r1, y1 - c), (r1, y0 + c), (r1 - c, y0), (r0 + c, y0)]
        return loft([[(r * np.sin(x), y, zc + r * np.cos(x)) for r, y in s] for x in a], m)
    belt = strap(-0.36, 0.36, R - 0.07, R + 0.07, ang, COAL) + strap(0.24, 0.30, R, R + 0.095, ang * 0.985, STEEL, 0.012) + strap(-0.30, -0.24, R, R + 0.095, ang * 0.985, STEEL, 0.012)
    clip = box(0, 0, -0.27, 0.30, 0.98, 0.10, STEEL, 0.03)
    clasp = lathe([(0.26, -0.12), (0.325, -0.12), (0.35, -0.10), (0.35, 0.0), (0.325, 0.02), (0.26, 0.02)], n, SMOKE, cyclic=True)
    clasps = clasp.move(0, -0.385, 0) + clasp.move(0, 0.375, 0)
    def pouch(a):
        p = box(0, 0, 0.09, 0.44, 0.62, 0.24, GRAPHITE, 0.045) + box(0, 0.17, 0.115, 0.475, 0.30, 0.255, STEEL, 0.05) + slab(0, 0.035, 0.245, 0.11, 0.13, 0.05, BONE, 0.014)
        t = np.radians(a)
        return p.rot("y", a).move(R * np.sin(t), 0, zc + R * np.cos(t))
    return belt + clip + (clasps + cap).scale(0.92, 0.80, 0.92).move(0, 0, 0.02) + pouch(-20.5) + pouch(20.5)


def m_cowl():
    # Half head as a control table, front centre (x = 0) round to back centre.
    # Rows run chin to crown; each point is (x, z), `rise` lifts the jaw line.
    rows = [  # y, then nine (x, z) columns
        (-1.00, (0, .68), (.10, .675), (.19, .62), (.30, .48), (.40, .25), (.44, .00), (.42, -.25), (.26, -.46), (0, -.54)),
        (-0.86, (0, .79), (.12, .775), (.235, .70), (.375, .51), (.52, .22), (.56, -.05), (.51, -.36), (.31, -.61), (0, -.68)),
        (-0.70, (0, .755), (.125, .745), (.265, .675), (.42, .50), (.585, .20), (.625, -.08), (.565, -.42), (.335, -.68), (0, -.77)),
        (-0.59, (0, .80), (.115, .785), (.27, .685), (.44, .51), (.615, .20), (.655, -.09), (.59, -.45), (.35, -.72), (0, -.81)),
        (-0.53, (0, .775), (.125, .76), (.275, .685), (.455, .515), (.63, .20), (.67, -.10), (.605, -.47), (.355, -.74), (0, -.83)),
        (-0.46, (0, .82), (.105, .795), (.28, .695), (.465, .52), (.645, .20), (.685, -.10), (.615, -.48), (.36, -.76), (0, -.85)),
        (-0.36, (0, .80), (.105, .785), (.285, .705), (.475, .53), (.66, .20), (.70, -.10), (.63, -.50), (.37, -.79), (0, -.88)),
        (-0.29, (0, .985), (.105, .84), (.29, .73), (.49, .555), (.675, .20), (.71, -.11), (.64, -.51), (.375, -.81), (0, -.90)),
        (-0.12, (0, .965), (.095, .81), (.285, .73), (.505, .57), (.69, .20), (.72, -.11), (.65, -.53), (.38, -.83), (0, -.925)),
        (0.02, (0, .915), (.10, .765), (.285, .665), (.50, .515), (.695, .19), (.73, -.12), (.66, -.54), (.385, -.85), (0, -.94)),
        (0.14, (0, .90), (.12, .785), (.30, .675), (.51, .53), (.70, .19), (.735, -.12), (.665, -.55), (.39, -.86), (0, -.95)),
        (0.22, (0, .945), (.13, .905), (.325, .81), (.545, .61), (.705, .19), (.735, -.12), (.665, -.55), (.39, -.86), (0, -.95)),
        (0.44, (0, .875), (.13, .845), (.315, .755), (.525, .555), (.69, .18), (.72, -.12), (.65, -.54), (.38, -.84), (0, -.93)),
        (0.66, (0, .72), (.125, .695), (.29, .62), (.475, .45), (.62, .14), (.65, -.12), (.585, -.49), (.34, -.76), (0, -.84)),
        (0.84, (0, .48), (.10, .465), (.225, .41), (.365, .30), (.48, .08), (.50, -.12), (.45, -.39), (.265, -.58), (0, -.65)),
        (0.95, (0, .20), (.06, .195), (.135, .165), (.21, .11), (.27, .01), (.285, -.10), (.255, -.24), (.15, -.34), (0, -.38)),
        (0.985, (0, -.06),) + ((0, -.06),) * 8,
    ]
    lift = [0, 0, .01, .05, .16, .22, .20, .14, .12]  # the jaw climbs towards the ear
    T = []
    for y, *pts in rows:
        k = np.clip((-0.55 - y) / 0.45, 0, 1)
        T.append([(x, y + lift[i] * k, z) for i, (x, z) in enumerate(pts)])
    T = np.array(T)
    # The mouth opening: rows 0..6, columns 0..3. Double its border so the cowl
    # steps up from the skin with a crisp lip.
    mix = lambda a, b, t: a + (b - a) * t
    T = np.concatenate([T[:, :3], mix(T[:, 2:3], T[:, 3:4], 0.90), T[:, 3:]], 1)
    T = np.concatenate([T[:6], mix(T[5:6], T[6:7], 0.95), T[6:]], 0)
    skin = np.zeros(T.shape[:2], bool)
    skin[:7, :4] = True
    d = T * [1, 0, 1]
    d[..., 2] += 0.05
    d /= np.linalg.norm(d, axis=2)[..., None] + 1e-9
    T = T + d * np.where(skin, 0, 0.045)[..., None]
    nc = T.shape[1]
    full = np.concatenate([T, (T * [-1, 1, 1])[:, nc - 2:0:-1]], 1)

    def mat(i, j):
        j = j if j < nc - 1 else 2 * (nc - 1) - 1 - j
        if i < 0:
            return COAL
        if i < 6 and j < 3:
            return STEEL if i in (3, 4) and j < 2 else SMOKE
        return GRAPHITE if j != 0 or i < 8 else STEEL
    head = loft(full, mat)
    # Eyes: plates set in the sockets under the brow.
    outline = [(.135, .035), (.225, -.025), (.36, -.02), (.47, .045), (.53, .155), (.42, .125), (.27, .085)]
    z = [max(hit_z(head, x, y), 0.4) + 0.022 for x, y in outline]
    n = len(outline)
    ring = lambda dz: [(x, y, a + dz) for (x, y), a in zip(outline, z)]
    eye = loft([ring(-0.10), ring(0.0)], ARC)
    # Ears: broad blades growing out of the temples, hollowed in front.
    def ear(cx, cy, cz, w, d):
        return [(cx + w * a, cy + e, cz + d * b) for a, b, e in ((1, .0, 0), (.55, .85, 0), (.0, .50, 0), (-.60, .85, 0), (-1.0, .0, 0), (.0, -1.2, 0))]
    ears = loft([ear(.455, .36, .03, .275, .36), ear(.475, .74, .02, .235, .27), ear(.505, 1.06, -.01, .165, .185), ear(.54, 1.40, -.05, .085, .10),
                 ear(.57, 1.72, -.09, .0, .0)], lambda i, j: RUBBER if j in (1, 2) else STEEL)
    # Neck, torso and a short cape whose hem is cut in points.
    n = 20
    a = (np.arange(n) + 0.5) * 2 * np.pi / n

    def oval(y, rx, rz, cz=-.10, sq=1.0, hem=0.0):
        f = lambda v: np.sign(v) * np.abs(v) ** sq
        return np.column_stack([rx * f(np.sin(a)), np.broadcast_to(y, n) + hem, cz + rz * f(np.cos(a))])
    neck = loft([oval(-0.55, .40, .40, -.08), oval(-1.00, .43, .43, -.08), oval(-1.30, .47, .46, -.09)], COAL)
    torso = loft([oval(-1.30, .60, .40), oval(-1.46, 1.02, .56, sq=.85), oval(-1.72, 1.04, .66, sq=.80), oval(-2.06, .94, .62, sq=.80), oval(-2.46, .72, .50, sq=.80)], GRAPHITE)
    front = np.clip(np.cos(a), 0, 1) ** 2
    point = np.where(np.arange(n) % 2 == 0, -.13, .07) * (1 - front) + .30 * front
    cape = loft([oval(-1.06, .46, .44), oval(-1.20, .74, .52), oval(-1.31, 1.16, .60, sq=.92), oval(-1.44, 1.38, .68, sq=.88), oval(-1.70, 1.45, .74, sq=.86, hem=point * .35),
                 oval(-1.98, 1.42, .76, sq=.86, hem=point), oval(-1.98, 1.32, .68, sq=.86, hem=point), oval(-1.62, 1.30, .60, sq=.86, hem=point * .3), oval(-1.36, .60, .40)], lambda i, j: RUBBER if i > 5 else COAL)
    collar = lathe([(.50, 0), (.60, -.05), (.64, -.11), (.58, -.18), (.44, -.10), (.44, 0)], 16, lambda i, j: SMOKE if i in (0, 5) else STEEL, cyclic=True).scale(1, 1, .92).move(0, -1.01, -.09)
    badge = plate(emblem_outline(0.03) * 0.46, 0.05, 0.03, 0.02, SMOKE, BONE, sym=True).rot("x", 4).move(0, -1.985, .535)
    plinth = (box(0, -2.50, -.12, 1.30, .20, .84, STEEL, .03) + box(0, -2.67, -.12, 1.62, .18, 1.06, GRAPHITE, .03) + box(0, -2.84, -.12, 1.94, .18, 1.28, COAL, .03))
    return head + (eye + ears).mirror() + neck + torso + cape + collar + badge + plinth


MODELS = [
    ("emblem", "Bat emblem", m_emblem),
    ("cowl", "Cowl bust", m_cowl),
    ("batarang", "Batarang", m_batarang),
    ("signal", "Signal searchlight", m_signal),
    ("grapple", "Grapple gun", m_grapple),
    ("car", "Armoured car", m_car),
    ("gargoyle", "Gargoyle", m_gargoyle),
    ("tower", "Gotham tower", m_tower),
    ("console", "Cave console", m_console),
    ("capsule", "Belt capsule", m_capsule),
]


# --------------------------------------------------------------------------
# Quantise and validate
# --------------------------------------------------------------------------
def quantise(part):
    """Centre, scale to the unit sphere, round to fixed point, weld, orient."""
    allv = np.vstack([v for v, _, _ in part.shells])
    c = (allv.min(0) + allv.max(0)) / 2
    k = (ONE - 2) / np.linalg.norm(allv - c, axis=1).max()
    out = []
    for v, t, m in part.shells:
        q = np.rint((v - c) * k).astype(np.int64)
        u, inv = np.unique(q, axis=0, return_inverse=True)
        t = inv.reshape(-1)[t]
        keep = (t[:, 0] != t[:, 1]) & (t[:, 1] != t[:, 2]) & (t[:, 2] != t[:, 0])
        t, m = t[keep], np.asarray(m)[keep]
        a, b, d = (u[t[:, i]].astype(float) for i in range(3))
        if (a * np.cross(b, d)).sum() < 0:
            t = t[:, ::-1]
        used, inv = np.unique(t, return_inverse=True)
        out.append((u[used], inv.reshape(t.shape), m))
    return out


def face_normals(v, t):
    a, b, c = (v[t[:, i]].astype(float) for i in range(3))
    n = np.cross(b - a, c - a)
    return n, np.linalg.norm(n, axis=1)


def check_shell(v, t):
    e = []
    if t.min() < 0 or t.max() >= len(v):
        return ["index out of range"]
    n, ln = face_normals(v, t)
    if (ln < 1).any():
        return ["%d degenerate triangles" % (ln < 1).sum()]
    d = t[:, [0, 1, 1, 2, 2, 0]].reshape(-1, 2)
    code = d[:, 0] * 100000 + d[:, 1]
    rev = d[:, 1] * 100000 + d[:, 0]
    if len(np.unique(code)) != len(code) or not np.array_equal(np.sort(code), np.sort(rev)):
        e.append("not a closed, consistently wound manifold")
    a, b, c = (v[t[:, i]].astype(float) for i in range(3))
    if (a * np.cross(b, c)).sum() <= 0:
        e.append("inside out")
    # A point just outside each face must be outside the shell.
    o = (a + b + c) / 3 + n / ln[:, None] * 2.0
    ray = np.array([0.5377, 0.6121, 0.5798])
    ray /= np.linalg.norm(ray)
    e1, e2 = b - a, c - a
    p = np.cross(ray, e2)
    det = (e1 * p).sum(1)
    ok = np.abs(det) > 1e-9
    e1, e2, p, det, a0 = e1[ok], e2[ok], p[ok], det[ok], a[ok]
    bad = 0
    for s in o:
        w = s - a0
        u = (w * p).sum(1) / det
        q = np.cross(w, e1)
        g = q @ ray / det
        r = (e2 * q).sum(1) / det
        bad += int(((u >= 0) & (g >= 0) & (u + g <= 1) & (r > 0)).sum() & 1)
    if bad:
        e.append("%d faces point inwards or lie inside a fold" % bad)
    return e


def check_overlap(shells):
    """Pairs of faces from different shells in one plane, facing the same way,
    and overlapping: they would z-fight."""
    P, N, S = [], [], []
    for i, (v, t, _) in enumerate(shells):
        n, ln = face_normals(v, t)
        P.append(v[t].astype(float)); N.append(n / ln[:, None]); S += [i] * len(t)
    P, N, S = np.vstack(P), np.vstack(N), np.array(S)
    D = (N * P[:, 0]).sum(1)
    lo, hi = P.min(1), P.max(1)
    bad = set()
    for i in range(len(P)):
        j = np.nonzero((S > S[i]) & (N @ N[i] > 0.9995) & (np.abs(P.mean(1) @ N[i] - D[i]) < 25)
                       & (lo < hi[i] - 20).any(1) & (hi > lo[i] + 20).any(1)
                       & (np.abs((P @ N[i]) - D[i]).max(1) < 25))[0]
        if not len(j):
            continue
        u = P[i, 1] - P[i, 0]
        u /= np.linalg.norm(u)
        w = np.cross(N[i], u)
        A = np.stack([P[i] @ u, P[i] @ w], 1)
        for k in j:
            B = np.stack([P[k] @ u, P[k] @ w], 1)
            sep = False
            for T in (A, B):
                for a, b in zip(T, np.roll(T, -1, 0)):
                    ax = np.array([b[1] - a[1], a[0] - b[0]])
                    ax /= np.linalg.norm(ax) + 1e-9
                    x, y = A @ ax, B @ ax
                    if x.max() < y.min() + 20 or y.max() < x.min() + 20:
                        sep = True
            if not sep:
                bad.add((int(S[i]), int(S[k])))
    return ["shells %d and %d share an overlapping plane" % b for b in sorted(bad)]


def build():
    """[(ident, title, shells)] with every shell validated."""
    out, errors = [], []
    for ident, title, f in MODELS:
        shells = quantise(f())
        for i, (v, t, _) in enumerate(shells):
            errors += ["%s: shell %d (%d tris): %s" % (ident, i, len(t), e) for e in check_shell(v, t)]
        if not any(e.startswith(ident) for e in errors):
            errors += ["%s: %s" % (ident, e) for e in check_overlap(shells)]
        out.append((ident, title, shells))
    return out, errors


# --------------------------------------------------------------------------
# Output
# --------------------------------------------------------------------------
HEAD = '''//! The VOS 3D models.
//!
//! Generated by `tools/gen_models.py` -- do not edit by hand. Original low-poly
//! geometry, built from closed solids and checked after quantisation: indices in
//! range, no degenerate triangles, every solid a closed outward-wound manifold,
//! no overlapping coplanar faces.
//!
//! Positions are fixed point, `ONE` = 1.0, centred on the bounding box; every
//! model fits inside a sphere of radius `ONE`, so it can turn freely without
//! being rescaled. x is right, y is up, +z faces the viewer. Triangles wind
//! counter-clockwise seen from outside. Normals are per face, scaled to 127.

/// Fixed-point 1.0 for `Model::positions`.
pub const ONE: i32 = %d;

/// What a face is made of. Neutral grey only: see VISION.md.
pub struct Material {
    pub name: &'static str,
    /// Base grey level, 0..=255.
    pub grey: u8,
    /// Drawn at `grey` regardless of the light.
    pub emissive: bool,
}

pub static MATERIALS: [Material; %d] = [
%s
];

pub struct Model {
    pub name: &'static str,
    pub title: &'static str,
    pub positions: &'static [[i16; 3]],
    /// Indices into `positions`.
    pub triangles: &'static [[u16; 3]],
    /// One outward normal per triangle.
    pub normals: &'static [[i8; 3]],
    /// One index into `MATERIALS` per triangle.
    pub materials: &'static [u8],
    /// Bounding box in the same units as `positions`.
    pub min: [i16; 3],
    pub max: [i16; 3],
}

'''


def rows(vals, per):
    s = ["[%s]," % ",".join(map(str, v)) if np.ndim(v) else "%d," % v for v in vals]
    return "\n".join("    " + " ".join(s[i:i + per]) for i in range(0, len(s), per))


def write(models):
    mats = "\n".join('    Material { name: "%s", grey: 0x%02x, emissive: %s },' % (n, g, str(e).lower()) for n, g, e in MATERIALS)
    src = [HEAD % (ONE, len(MATERIALS), mats)]
    table, size, stats = [], 0, []
    for ident, title, shells in models:
        V, T, N, M, base = [], [], [], [], 0
        for v, t, m in shells:
            n, ln = face_normals(v, t)
            V.append(v); T.append(t + base); M.append(m)
            N.append(np.rint(n / ln[:, None] * 127).astype(int))
            base += len(v)
        V, T, N, M = np.vstack(V), np.vstack(T), np.vstack(N), np.concatenate(M)
        assert len(V) < 65536 and np.abs(V).max() < 32768
        up = ident.upper()
        for nm, ty, d, per in (("POSITIONS", "[i16; 3]", V, 6), ("TRIANGLES", "[u16; 3]", T, 8),
                               ("NORMALS", "[i8; 3]", N, 8), ("MATERIALS", "u8", M, 40)):
            src.append("#[rustfmt::skip]\nstatic %s_%s: [%s; %d] = [\n%s\n];\n\n" % (up, nm, ty, len(d), rows(d, per)))
        size += len(V) * 6 + len(T) * 10
        lo, hi = V.min(0), V.max(0)
        table.append('    Model {\n        name: "%s",\n        title: "%s",\n        positions: &%s_POSITIONS,\n        triangles: &%s_TRIANGLES,\n'
                     '        normals: &%s_NORMALS,\n        materials: &%s_MATERIALS,\n        min: [%d, %d, %d],\n        max: [%d, %d, %d],\n    },'
                     % ((ident, title, up, up, up, up) + tuple(lo) + tuple(hi)))
        stats.append((ident, len(shells), len(V), len(T)))
    src.append("pub static MODELS: [Model; %d] = [\n%s\n];\n" % (len(models), "\n".join(table)))
    open(OUT, "w").write("".join(src))
    for s in stats:
        print("%-10s %3d solids %5d vertices %5d triangles" % s)
    print("%s: %d models, %d triangles, %.1f KB of data" % (OUT, len(models), sum(s[3] for s in stats), size / 1024))


def main():
    models, errors = build()
    if errors:
        print("\n".join(errors), file=sys.stderr)
        if "--force" not in sys.argv:
            sys.exit("%d problems; nothing written" % len(errors))
    write(models)


if __name__ == "__main__":
    main()
