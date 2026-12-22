#!/usr/bin/env python3
"""Check and compare E, F, G and H amplifier banks with reactive loads.

python3 -B benchmarks/controlled_ac.py --baseline PATH --candidate PATH --pairs 6

The default requires identical CSV bytes. Use --compare-phasors for builds
with different arithmetic. Check every node and separately probe signed
currents for the shared drive and both stage types before timing node CSV.
Each stage adds four nodes plus E, H and L branch currents. The drive adds
two unknowns, giving a dense control and sparse cases of 100 and 506.
"""
import cmath
import math

from ac_compare import compare, verify_csv

STAGES = (4, 14, 72)
POINTS = 65
STEP_HZ = 1_000_000
GMIN = 1e-12
DRIVE = cmath.rect(1, math.radians(30))
PROBES = [(f"I{component}({branch})", "A")
          for branch in ("Vdrive", "Eamp0", "Hbuf0", "L0", "Eamp1", "Hbuf1", "L1")
          for component in ("R", "I")]


def make_deck(count):
    lines = ["* Controlled-source amplifiers", "Vdrive src 0 AC 1 30"]
    for i in range(count):
        # Both named controls look forward. F reads the current through H,
        # which in turn senses the current supplied to the RLC load by E.
        lines.extend([
            f"Fcopy{i} 0 out{i} hbuf{i} 1.5",
            f"Hbuf{i} sense{i} 0 eamp{i} 500",
            f"Rh{i} sense{i} 0 2k",
            f"Gmix{i} out{i} 0 0 src 1m",
            f"Ro{i} out{i} 0 1k",
            f"Co{i} out{i} 0 47p",
            f"Eamp{i} amp{i} 0 src 0 2",
            f"L{i} amp{i} n{i} 10u",
            f"Rl{i} n{i} 0 {1 + i % 2}k",
            f"Cl{i} n{i} 0 22p",
            f"Rin{i} src 0 10k",
            f"Cin{i} src 0 10p",
        ])
    lines.extend([f".ac lin {POINTS} 0 {(POINTS - 1) * STEP_HZ}", ".end", ""])
    return "\n".join(lines).encode("ascii")


def stage(s, r):
    # Currents enter the first pin. Reducing the shunt admittance behind
    # the series inductor also works at zero frequency, where L is a short.
    amp = 2 * DRIVE
    load = 1 / r + GMIN + s * 22e-12
    node = amp / (1 + s * 10e-6 * load)
    coil = load * node
    ie = -coil - GMIN * amp
    sense = 500 * ie
    ih = -(1 / 2000 + GMIN) * sense
    # F injects into out. G has reversed control pins and also injects.
    out = (1.5 * ih + 1e-3 * DRIVE) / (1 / 1000 + GMIN + s * 47e-12)
    return (out, sense, amp, node), (ie, ih, coil)


def reference_rows(count, probes):
    for index in range(POINTS):
        hz = STEP_HZ * index
        s = complex(0, math.tau * hz)
        even, i_even = stage(s, 1000)
        odd, i_odd = stage(s, 2000)
        if probes:
            supply = -DRIVE * (GMIN + count * (1 / 10000 + s * 10e-12))
            currents = (supply, *i_even, *i_odd)
            expected = [part for x in currents for part in (x.real, x.imag)]
        else:
            values = [DRIVE]
            for i in range(count):
                values.extend(odd if i % 2 else even)
            expected = [part for x in values for part in (abs(x), cmath.phase(x))]
        yield hz, expected


def verify(data, count, probes, baseline=None):
    header = ["Frequency (Hz)"]
    if probes:
        header.extend(f"{expr} ({unit})" for expr, unit in probes)
    else:
        nodes = ["src"]
        for i in range(count):
            nodes.extend([f"out{i}", f"sense{i}", f"amp{i}", f"n{i}"])
        for node in nodes:
            header.extend([f"{node}_mag (V)", f"{node}_phase (deg)"])
    verify_csv(data, header, reference_rows(count, probes), baseline)


if __name__ == "__main__":
    compare(__doc__, "Stages", STAGES, lambda n: 7 * n + 2, POINTS, make_deck, PROBES, verify)
