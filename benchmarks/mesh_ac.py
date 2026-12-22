#!/usr/bin/env python3
"""Exercise high-fill AC factors on a resistive complete graph with shunt capacitors.

python3 -B benchmarks/mesh_ac.py --baseline PATH --candidate PATH --pairs 6
"""
import cmath
import math

from ac_compare import compare, verify_csv

SIZES = (64, 128, 256)
POINTS = 17
GMIN = 1e-12
PROBES = (("VR(n0)", "V"), ("VI(n0)", "V"), ("VR(n1)", "V"), ("VI(n1)", "V"))


def make_deck(n):
    # Alternate source orientation for equal and opposite 1 mA AC injections.
    lines = ["* Differential drive on a complete RC network"]
    for i in range(n):
        node = f"n{i}"
        pins = f"{node} 0" if i % 2 else f"0 {node}"
        lines.extend([f"I{i} {pins} AC 1m", f"R{i} {node} 0 1k", f"C{i} {node} 0 1n"])
    for i in range(n):
        lines.extend(f"Rb{i}_{j} n{i} n{j} 50k" for j in range(i))
    lines.extend([f".ac lin {POINTS} 0 4Meg", ".end", ""])
    return "\n".join(lines).encode("ascii")


def rows(n, probes):
    # Summing KCL eliminates all edges, so the node voltages sum to zero.
    # Consequently sum_j (V_i - V_j)/R = n*V_i/R for every node.
    for i in range(POINTS):
        hz = 250_000 * i
        v = 1e-3 / complex(1e-3 + GMIN + n / 50_000, math.tau * hz * 1e-9)
        if probes:
            yield hz, (v.real, v.imag, -v.real, -v.imag)
        else:
            yield hz, [abs(v), cmath.phase(v), abs(v), cmath.phase(-v)] * (n // 2)


def verify(data, n, probes, baseline=None):
    header = ["Frequency (Hz)"]
    if probes:
        header.extend(f"{expr} ({unit})" for expr, unit in PROBES)
    else:
        for i in range(n):
            header.extend([f"n{i}_mag (V)", f"n{i}_phase (deg)"])
    verify_csv(data, header, rows(n, probes), baseline)


if __name__ == "__main__":
    compare(__doc__, "Nodes", SIZES, int, POINTS, make_deck, PROBES, verify)
