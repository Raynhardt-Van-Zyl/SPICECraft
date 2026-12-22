#!/usr/bin/env python3
"""Compare common-emitter AC banks against an independent load-line calculation.

python3 -B benchmarks/bjt_ac.py --baseline PATH --candidate PATH --pairs 10
"""
import cmath
import math

from ac_compare import compare, verify_csv

POINTS = 65
COUNTS = (16, 128, 256)
VT = 1.380649e-23 * 300.15 / 1.602176634e-19
IS, BF, BR = 1e-13, 100., 4.
VB, VCC = 0.57, 3.
DRIVE = cmath.rect(1e-3, math.radians(23))
SHUNT = 1e-12
PROBES = [(f"I{part}({name})", "A") for name in ("Vcc", "Vbase") for part in ("R", "I")]


def make_deck(count):
    lines = ["* Bipolar current and charge", "Vcc rail 0 3", "Vbase b 0 DC .57 AC 1m 23"]
    for i in range(count):
        lines += [f"R{i} rail c{i} {1 + i % 2}k", f"Q{i} c{i} b 0 N"]
    lines.extend([".model N NPN(IS=1e-13 BF=100 BR=4 TF=.7n TR=12n VAF=60 VAR=40 "
                  "CJE=17p CJC=4p VJE=1.4 VJC=.8 MJE=.5 MJC=.5)",
                  ".ac lin 65 0 64Meg", ".end", ""])
    return "\n".join(lines).encode("ascii")


def stage(r):
    # Bisect the DC collector load line with Vbe fixed. The collector
    # stays above the base and both depletion laws are below their knees.
    forward = IS * math.expm1(VB / VT)
    low, high = VB, VCC
    for _ in range(60):
        vc = (low + high) / 2
        vbc = VB - vc
        reverse = IS * math.expm1(vbc / VT)
        scale = 1 - vbc / 60 - VB / 40
        ic = (forward - reverse) * scale - reverse / BR
        residual = (VCC - vc) / r - ic - SHUNT * vc
        if residual > 0:
            low = vc
        else:
            high = vc
    if vc <= VB or abs(residual) > 1e-15:
        raise ValueError("no valid forward-active bias")
    gf = (IS + forward) / VT
    gr = IS * math.exp(vbc / VT) / VT
    # Ic = (IF - IR) * scale - IR/BR. Differentiate with respect to
    # the independent terminal differences Vbe and Vbc.
    dbe = gf * scale - (forward - reverse) / 40
    dbc = -gr * (scale + 1 / BR) - (forward - reverse) / 60
    # Qbe includes forward transit charge TF * IF * scale. Its derivative
    # with respect to Vbc contributes to the current at the base.
    cbe = 17e-12 / math.sqrt(1 - VB / 1.4) + .7e-9 * (gf * scale - forward / 40)
    cross = -.7e-9 * forward / 60
    cbc = 4e-12 / math.sqrt(1 - vbc / .8) + 12e-9 * gr

    def response(s):
        out = DRIVE * (s * cbc - dbe - dbc) / (1 / r + SHUNT - dbc + s * cbc)
        ib = DRIVE * (gf / BF + s * cbe) + (DRIVE - out) * (gr / BR + s * (cbc + cross))
        return out, out / r, -ib

    return response


def reference_rows(count, probes):
    stages = [stage(r) for r in (1000., 2000.)]
    for i in range(POINTS):
        hz = i * 1_000_000
        out, rail, base = zip(*(branch(complex(0, math.tau * hz)) for branch in stages),
                              strict=True)
        if probes:
            currents = (sum(rail) * (count // 2), sum(base) * (count // 2) - DRIVE * SHUNT)
            values = [v for x in currents for v in (x.real, x.imag)]
        else:
            nodes = (0j, DRIVE) + out * (count // 2)
            values = [v for x in nodes for v in (abs(x), cmath.phase(x))]
        yield hz, values


def verify(data, count, probes, baseline=None):
    header = ["Frequency (Hz)"]
    if probes:
        header.extend(f"{name} ({unit})" for name, unit in PROBES)
    else:
        for node in ["rail", "b", *(f"c{i}" for i in range(count))]:
            header.extend([f"{node}_mag (V)", f"{node}_phase (deg)"])
    verify_csv(data, header, reference_rows(count, probes), baseline)


if __name__ == "__main__":
    compare(__doc__, "BJTs", COUNTS, lambda n: n + 4, POINTS, make_deck, PROBES, verify)
