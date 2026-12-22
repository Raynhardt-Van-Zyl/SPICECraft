#!/usr/bin/env python3
"""Compare sparse affine behavioral sources with independent loaded amplifier equations.

python3 -B benchmarks/behavioral_ac.py --baseline PATH --candidate PATH --pairs 6

This is the B-source equivalent of controlled_ac.py, with nonzero DC offsets.
The small-signal gains, signed currents, loads and matrix dimensions agree.
"""
from ac_compare import compare
from controlled_ac import POINTS, STAGES, STEP_HZ, verify

PROBES = [(f"I{component}({branch})", "A")
          for branch in ("Vdrive", "Bamp0", "Bbuf0", "L0", "Bamp1", "Bbuf1", "L1")
          for component in ("R", "I")]


def make_deck(count):
    lines = ["* Affine behavioral amplifiers", "Vdrive src 0 AC 1 30"]
    for i in range(count):
        # Forward current references resolve through two B voltage sources.
        # Each offset has zero derivative, including at zero AC frequency.
        lines.extend([
            f"Bcopy{i} 0 out{i} I={{1.5*I(Bbuf{i})+1m*V(src)+2m}}",
            f"Bbuf{i} sense{i} 0 V={{500*I(Bamp{i})+2}}",
            f"Rh{i} sense{i} 0 2k",
            f"Ro{i} out{i} 0 1k",
            f"Co{i} out{i} 0 47p",
            f"Bamp{i} amp{i} 0 V={{2*V(src)+4}}",
            f"L{i} amp{i} n{i} 10u",
            f"Rl{i} n{i} 0 {1 + i % 2}k",
            f"Cl{i} n{i} 0 22p",
            f"Rin{i} src 0 10k",
            f"Cin{i} src 0 10p",
        ])
    lines.extend([f".ac lin {POINTS} 0 {(POINTS - 1) * STEP_HZ}", ".end", ""])
    return "\n".join(lines).encode("ascii")


if __name__ == "__main__":
    compare(__doc__, "Stages", STAGES, lambda n: 7 * n + 2, POINTS, make_deck, PROBES, verify)
