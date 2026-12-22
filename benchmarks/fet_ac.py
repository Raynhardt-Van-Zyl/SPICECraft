#!/usr/bin/env python3
"""Check mixed JFET and MOS1 amplifier banks and time their full AC sweeps.

python3 -B benchmarks/fet_ac.py --baseline PATH --candidate PATH --pairs 10

An equal number of two amplifier types share a supply. Each type has a
separate gate drive. Three sources add six unknowns to the drain count.
"""
import cmath
import csv
import math

from ac_compare import compare

STAGES = (16, 128, 256)
POINTS = 65
STEP = 10_000_000
GMIN = 1e-12
GATES = (cmath.rect(1, math.radians(30)), cmath.rect(0.5, math.radians(-45)))
PROBES = [(f"I{component}({source})", "A")
          for source in ("Vdd", "Vj", "Vm") for component in ("R", "I")]


def make_deck(count):
    lines = ["* Mixed common-source amplifiers", "Vdd rail 0 10",
             "Vj gj 0 DC -.5 AC 1 30", "Vm gm 0 DC 2 AC .5 -45"]
    for i in range(count):
        lines.append(f"R{i} rail d{i} {1 + i % 2}k")
        if i % 2:
            lines.append(f"M{i} d{i} gm 0 0 MN W=12u L=3u")
        else:
            lines.append(f"J{i} d{i} gj 0 JN")
    lines.extend([".model JN NJF(VTO=-2 BETA=200u LAMBDA=.02 IS=0 CGS=12p CGD=5p PB=1)",
                  ".model MN NMOS(LEVEL=1 VTO=1 KP=200u LAMBDA=.02 CGSO=2n CGDO=5n "
                  "CGBO=7n CBD=17p PB=1 MJ=.5)",
                  f".ac lin {POINTS} 0 {(POINTS - 1) * STEP}", ".end", ""])
    return "\n".join(lines).encode("ascii")


def amplifier(mos, hz):
    # At saturation Id = a * overdrive² * (1 + lambda * Vd).
    # The MOS1 coefficient includes W / (2 L).
    r, a, overdrive = (2000., 400e-6, 1.) if mos else (1000., 200e-6, 1.5)
    dc = a * overdrive ** 2
    gds = .02 * dc
    bias = (10 / r - dc) / (1 / r + GMIN + gds)
    if bias <= overdrive:
        raise ValueError("analytical saturation assumption failed")
    gm = 2 * a * overdrive * (1 + .02 * bias)
    if mos:
        cg = 2e-9 * 12e-6 + 7e-9 * 3e-6  # source and body tied
        cgd = 5e-9 * 12e-6
        cbd = 17e-12 / math.sqrt(1 + bias)
    else:
        cg = 12e-12 / math.sqrt(1.5)
        cgd = 5e-12 / math.sqrt(1.5 + bias)
        cbd = 0.
    s = complex(0, math.tau * hz)
    gate = GATES[mos]
    out = gate * (s * cgd - gm) / (1 / r + gds + GMIN + s * (cgd + cbd))
    return out, out / r, s * (cgd * (out - gate) - cg * gate)


def verify(data, count, probes):
    rows = csv.reader(data.decode("ascii").splitlines(), strict=True)
    header = ["Frequency (Hz)"]
    if probes:
        header.extend(f"{expr} ({unit})" for expr, unit in PROBES)
    else:
        for node in ["rail", "gj", "gm", *(f"d{i}" for i in range(count))]:
            header.extend([f"{node}_mag (V)", f"{node}_phase (deg)"])
    if next(rows, None) != header:
        raise ValueError("unexpected CSV header")
    for i in range(POINTS):
        hz = STEP * i
        row = next(rows, None)
        if row is None or len(row) != len(header) or float(row[0]) != hz:
            raise ValueError(f"missing or malformed row at {hz} Hz")
        outputs, rail, gates = zip(amplifier(False, hz), amplifier(True, hz), strict=True)
        if probes:
            currents = [sum(rail) * (count // 2)]
            currents.extend((count // 2) * ig - GMIN * vg for ig, vg in zip(gates, GATES))
            expected = [part for x in currents for part in (x.real, x.imag)]
        else:
            values = (0j, *GATES) + outputs * (count // 2)
            expected = [v for x in values for v in (abs(x), cmath.phase(x))]
        for label, raw, ref in zip(header[1:], row[1:], expected, strict=True):
            value = math.radians(float(raw)) if label.endswith("(deg)") else float(raw)
            if not math.isclose(value, ref, rel_tol=1e-8, abs_tol=2e-10):
                raise ValueError(f"{label} at {hz} Hz gave {value}, expected {ref} "
                                 "(phases compared in radians)")
    if next(rows, None) is not None:
        raise ValueError("extra CSV records")


if __name__ == "__main__":
    compare(__doc__, "Stages", STAGES, lambda n: n + 6, POINTS, make_deck, PROBES, verify)
