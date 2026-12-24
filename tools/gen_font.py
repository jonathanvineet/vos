#!/usr/bin/env python3
"""Generate kernel/src/glyphs.rs -- outlines for the VOS system face.

The face is a monoline geometric sans defined as pen centre-lines rather than
as filled shapes or a bitmap. The kernel sweeps a round pen along these
polylines and bakes the result, so weight is a parameter and the type stays
smooth at any size.

Coordinates run x 0.0..0.60 and y 0.0 (cap line) .. 1.0 (baseline). The face is
monospaced, advance 0.72 of cap height.

Two things to watch when editing:
  * An arc that sweeps much past ~250 degrees closes up visually. Two such arcs
    make an S read as an 8 -- which is exactly what the first cut of this font
    did.
  * Where two arcs join, match their tangents or the join shows as a kink.

Usage:  python3 tools/gen_font.py
"""
import math

OUT = "kernel/src/glyphs.rs"


def arc(cx, cy, rx, ry, a0, a1, n):
    """Sample an elliptical arc. Angles in degrees, CCW, y measured downward."""
    return [
        (cx + rx * math.cos(math.radians(a)), cy - ry * math.sin(math.radians(a)))
        for a in [a0 + (a1 - a0) * i / (n - 1) for i in range(n)]
    ]


G = {}
G['A'] = [[(0.02,1.00),(0.30,0.00),(0.58,1.00)], [(0.115,0.66),(0.485,0.66)]]
G['B'] = [[(0.10,0.00),(0.10,1.00)],
          [(0.10,0.00)] + arc(0.32,0.235,0.20,0.235,90,-90,11) + [(0.10,0.47)],
          [(0.10,0.47)] + arc(0.32,0.735,0.22,0.265,90,-90,11) + [(0.10,1.00)]]
G['C'] = [arc(0.31,0.50,0.27,0.50,58,302,22)]
G['D'] = [[(0.10,0.00),(0.10,1.00)],
          [(0.10,0.00)] + arc(0.30,0.50,0.28,0.50,90,-90,15) + [(0.10,1.00)]]
G['E'] = [[(0.54,0.00),(0.10,0.00),(0.10,1.00),(0.54,1.00)], [(0.10,0.48),(0.44,0.48)]]
G['F'] = [[(0.54,0.00),(0.10,0.00),(0.10,1.00)], [(0.10,0.48),(0.44,0.48)]]
G['G'] = [arc(0.31,0.50,0.27,0.50,58,300,20)
          + [(0.52,0.87),(0.575,0.74),(0.58,0.60),(0.58,0.50),(0.36,0.50)]]
G['H'] = [[(0.08,0.00),(0.08,1.00)], [(0.52,0.00),(0.52,1.00)], [(0.08,0.50),(0.52,0.50)]]
G['I'] = [[(0.30,0.00),(0.30,1.00)]]
G['J'] = [[(0.50,0.00),(0.50,0.72)] + arc(0.30,0.72,0.20,0.28,0,-180,11)]
G['K'] = [[(0.08,0.00),(0.08,1.00)], [(0.54,0.00),(0.08,0.56)], [(0.24,0.40),(0.56,1.00)]]
G['L'] = [[(0.08,0.00),(0.08,1.00),(0.52,1.00)]]
G['M'] = [[(0.05,1.00),(0.05,0.00),(0.30,0.58),(0.55,0.00),(0.55,1.00)]]
G['N'] = [[(0.08,1.00),(0.08,0.00),(0.52,1.00),(0.52,0.00)]]
G['O'] = [arc(0.30,0.50,0.28,0.50,0,360,28)]
G['P'] = [[(0.10,1.00),(0.10,0.00)],
          [(0.10,0.00)] + arc(0.32,0.255,0.22,0.255,90,-90,13) + [(0.10,0.51)]]
G['Q'] = [arc(0.30,0.50,0.28,0.50,0,360,28), [(0.36,0.72),(0.58,1.04)]]
G['R'] = [[(0.10,1.00),(0.10,0.00)],
          [(0.10,0.00)] + arc(0.32,0.255,0.22,0.255,90,-90,13) + [(0.10,0.51)],
          [(0.30,0.51),(0.56,1.00)]]
# Two bowls meeting tangentially at the waist: the upper bowl's bottom is the
# lower bowl's top, and neither sweeps far enough to close.
G['S'] = [arc(0.30,0.26,0.21,0.24,22,270,18) + arc(0.30,0.74,0.21,0.24,90,-153,18)]
G['T'] = [[(0.02,0.00),(0.58,0.00)], [(0.30,0.00),(0.30,1.00)]]
G['U'] = [[(0.08,0.00),(0.08,0.70)] + arc(0.30,0.70,0.22,0.30,180,360,13) + [(0.52,0.00)]]
G['V'] = [[(0.02,0.00),(0.30,1.00),(0.58,0.00)]]
G['W'] = [[(0.00,0.00),(0.15,1.00),(0.30,0.34),(0.45,1.00),(0.60,0.00)]]
G['X'] = [[(0.05,0.00),(0.55,1.00)], [(0.55,0.00),(0.05,1.00)]]
G['Y'] = [[(0.05,0.00),(0.30,0.52),(0.55,0.00)], [(0.30,0.52),(0.30,1.00)]]
G['Z'] = [[(0.05,0.00),(0.55,0.00),(0.05,1.00),(0.55,1.00)]]
G['0'] = [arc(0.30,0.50,0.26,0.50,0,360,28)]
G['1'] = [[(0.13,0.17),(0.30,0.02),(0.30,1.00)]]
G['2'] = [arc(0.30,0.26,0.24,0.26,190,-25,17) + [(0.06,1.00),(0.56,1.00)]]
G['3'] = [arc(0.30,0.26,0.22,0.26,165,-60,15) + arc(0.30,0.74,0.24,0.26,60,-165,17)]
G['4'] = [[(0.44,1.00),(0.44,0.00),(0.04,0.70),(0.56,0.70)]]
G['5'] = [[(0.52,0.02),(0.12,0.02),(0.10,0.40),(0.258,0.405)]
          + arc(0.30,0.70,0.24,0.30,100,-140,17)]
G['6'] = [[(0.50,0.06),(0.36,0.005),(0.22,0.07),(0.12,0.26),(0.07,0.52),(0.06,0.70)],
          arc(0.30,0.70,0.24,0.30,180,-180,19)]
G['7'] = [[(0.05,0.02),(0.55,0.02),(0.24,1.00)]]
G['8'] = [arc(0.30,0.255,0.21,0.255,0,360,20), arc(0.30,0.745,0.245,0.255,0,360,20)]
G['9'] = [[(0.10,0.94),(0.24,0.995),(0.38,0.93),(0.48,0.74),(0.53,0.48),(0.54,0.30)],
          arc(0.30,0.30,0.24,0.30,0,360,19)]
G['.'] = [[(0.29,0.97),(0.31,0.97)]]
G[','] = [[(0.31,0.95),(0.24,1.10)]]
G['-'] = [[(0.12,0.52),(0.48,0.52)]]
G['_'] = [[(0.05,1.06),(0.55,1.06)]]
G['/'] = [[(0.05,1.05),(0.55,-0.05)]]
G[':'] = [[(0.29,0.36),(0.31,0.36)], [(0.29,0.86),(0.31,0.86)]]
G["'"] = [[(0.30,0.00),(0.30,0.22)]]
G['!'] = [[(0.30,0.00),(0.30,0.68)], [(0.29,0.97),(0.31,0.97)]]
G['?'] = [arc(0.30,0.24,0.21,0.24,200,-30,15) + [(0.30,0.50),(0.30,0.66)],
          [(0.29,0.97),(0.31,0.97)]]
G['('] = [arc(0.46,0.50,0.26,0.55,130,230,11)]
G[')'] = [arc(0.14,0.50,0.26,0.55,-50,50,11)]
G['['] = [[(0.42,0.00),(0.20,0.00),(0.20,1.00),(0.42,1.00)]]
G[']'] = [[(0.18,0.00),(0.40,0.00),(0.40,1.00),(0.18,1.00)]]
G['+'] = [[(0.10,0.50),(0.50,0.50)], [(0.30,0.30),(0.30,0.70)]]
G['='] = [[(0.10,0.38),(0.50,0.38)], [(0.10,0.62),(0.50,0.62)]]
G['<'] = [[(0.45,0.20),(0.15,0.50),(0.45,0.80)]]
G['>'] = [[(0.15,0.20),(0.45,0.50),(0.15,0.80)]]

ORDER = "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789.,-_/:'!?()[]+=<> "
ESC = {"'": "\\'", "\\": "\\\\"}

arms = []
for ch in ORDER:
    if ch == " ":
        arms.append("        b' ' => &[],")
        continue
    body = ",\n            ".join(
        "&[%s]" % ", ".join("(%.4f, %.4f)" % p for p in pl) for pl in G[ch]
    )
    arms.append("        b'%s' => &[\n            %s,\n        ]," % (ESC.get(ch, ch), body))

open(OUT, "w").write(
    '''//! Outlines for the VOS system face.
//!
//! Generated by `tools/gen_font.py` -- do not edit by hand.
//!
//! A monoline geometric sans, defined as centre-line strokes rather than as
//! filled shapes or a bitmap: `font` sweeps a round pen along these polylines
//! and bakes the result, so the type stays smooth at any size and its weight is
//! a parameter rather than a redraw.
//!
//! Coordinates run x 0.0..0.60 and y 0.0 (cap line) .. 1.0 (baseline), which
//! the face scales to the cap height it was asked for.

use crate::raster::Point;

/// Every character the face can set.
pub const CHARSET: &[u8] = b"%s";

/// Centre-line strokes for one character. Empty for space and the unmapped.
pub fn strokes(ch: u8) -> &'static [&'static [Point]] {
    match ch {
%s
        _ => &[],
    }
}
'''
    % (ORDER, "\n".join(arms))
)
print("%s: %d characters" % (OUT, len(ORDER)))
