#!/usr/bin/env python3
"""Check fast RC settling after switch closure and opening.

python3 -B benchmarks/switch_poles.py --binary target/release/spicecraft
Use --baseline PATH to show results before the restart change.
"""
import argparse
import csv
import math
from pathlib import Path
import re
import subprocess

from switch_events import CROSSING, ON, OFF, SHUNT


def simulate(binary, falling, capacitance_ff, minimum):
    gate, vt, resistance = ("1 200n 0", "0.475", 1) if falling else ("0 200n 1", "0.525", 100_000)
    deck = f"""* 1 V switched load with a fast pole
Vs vdd 0 1
Vg g 0 PWL(0 {gate})
S1 vdd out g 0 SW1
.model SW1 SW(RON=1 ROFF=1e12 VT={vt})
R1 out 0 {resistance}
C1 out 0 {capacitance_ff}f
.tran 2n 105.01n
.end
"""
    cmd = [binary, "--strict", "--tran-stats"]
    if minimum:
        cmd.extend(["--tran-min-step", minimum])
    run = subprocess.run([*cmd, "-"], input=deck, text=True, capture_output=True,
                         timeout=30, check=True)
    counts = re.match(r"^transient attempted=(\d+) accepted=(\d+) rejected=(\d+) ", run.stderr)
    if not counts:
        raise ValueError(f"Missing statistics for {binary}")
    attempted, accepted, rejected = map(int, counts.groups())
    before, after = (ON, OFF) if falling else (OFF, ON)
    load = 1 / resistance + SHUNT
    initial = before / (before + load)
    final = after / (after + load)
    tau = capacitance_ff * 1e-15 / (after + load)
    rows = csv.reader(run.stdout.splitlines())
    if next(rows, None) != ["Time (s)", "vdd", "g", "out"]:
        raise ValueError("Unexpected output columns")
    last, peak, outside, n = -1., 0., 0., 0
    for row in rows:
        t, supply, vgate, vout = map(float, row)
        expected_gate = 1 - t / 200e-9 if falling else t / 200e-9
        if (not all(map(math.isfinite, (t, supply, vgate, vout))) or t <= last
                or (not n and t != 0.) or abs(vgate - expected_gate) > 1e-10
                or abs(supply - 1.) > 1e-10):
            raise ValueError(f"Invalid switch trace {row}")
        exact = initial + (initial - final) * math.expm1(-max(0., t - CROSSING) / tau)
        peak = max(peak, abs(vout - exact))
        outside = max(outside, vout - max(initial, final), min(initial, final) - vout)
        last = t
        n += 1
    if (not math.isclose(last, 105.01e-9, rel_tol=1e-14)
            or n != accepted + 1 or attempted != accepted + rejected):
        raise ValueError("Incomplete trace or inconsistent statistics")
    return peak, outside, accepted, rejected


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=Path("target/release/spicecraft"))
    parser.add_argument("--baseline", type=Path)
    args = parser.parse_args()
    print("| Switch | C (fF) | Build | Minimum | Peak error (mV) | Excursion (mV) | Accepted | Rejected |")
    print("| --- | ---: | --- | --- | ---: | ---: | ---: | ---: |")
    failures = []
    for falling in (False, True):
        edge = "open" if falling else "close"
        for capacitance in (100, 1000, 10000, 100000):
            for tag, binary, limit in (("baseline", args.baseline, None),
                                       ("candidate", args.binary, None),
                                       ("candidate", args.binary, "1e-15")):
                if binary is None:
                    continue
                peak, outside, accepted, rejected = simulate(binary.resolve(), falling, capacitance, limit)
                print(f"| {edge} | {capacitance} | {tag} | {'1 fs' if limit else '2 ps'} | "
                      f"{1000 * peak:.6f} | {1000 * outside:.6f} | {accepted} | {rejected} |")
                # The explicit 1 fs grid permits 10,000 steps in the 10 ps
                # interval alone. Keep a tighter budget on adaptive defaults.
                budget = 12_000 if limit else 3_000
                if tag == "candidate" and (peak > 1e-3 or outside > 1e-4 or accepted + rejected > budget):
                    failures.append(f"{edge} {capacitance} fF minimum {limit or 'default'}")
    if failures:
        raise SystemExit("Outside voltage or trial budget for " + ", ".join(failures))


if __name__ == "__main__":
    main()
