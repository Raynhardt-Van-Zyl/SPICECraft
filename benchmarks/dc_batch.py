#!/usr/bin/env python3
"""Compare two release CLIs on fixed-coefficient DC source sweeps.

python3 benchmarks/dc_batch.py --baseline old/spicecraft --candidate new/spicecraft

Each 16- or 256-unknown ladder has a voltage sweep and a descending
current sweep. The 259 points leave a three-row tail after 256 points.
The timer covers CLI startup, strict stdin import, solving and CSV output.
Each case warms up both binaries once and alternates their order in timed
pairs. All CSV bytes must match the baseline. Each node must agree with
the analytical solution including 1 pS shunts to 1e-10 relative or 1e-12 V
absolute tolerance. MAD is the median absolute deviation. Speedup divides
the baseline median by the candidate median. No timing thresholds apply.
"""

import argparse
import csv
import math
import subprocess
from itertools import zip_longest
from pathlib import Path
from statistics import median
from time import perf_counter

POINTS = 259
R = 1000.0
SHUNT = 1e-12


def ladder(size, source):
    # One voltage-source branch, src and size - 2 unknown ladder nodes.
    nodes = ["src"] + [f"n{i}" for i in range(1, size - 1)]
    lines = ["* DC ladder", "Vdrive src 0 0.75"]
    for i, (a, b) in enumerate(zip(nodes, nodes[1:] + ["0"])):
        lines.append(f"R{i} {a} {b} 1k")
    # Both grid increments are exact binary fractions. Sweep through zero.
    step = 1 / 128 if source == "Vdrive" else -1 / 131072
    end = (POINTS // 2) * step
    lines.extend([
        "Ioffset 0 n1 125u", f"Idrive n1 {nodes[-1]} 250u",
        f".DC {source} {-end} {end} {step}", ".end", "",
    ])
    return "\n".join(lines).encode(), nodes, step


def check(data, nodes, source, step):
    rows = csv.reader(data.decode("ascii").splitlines(), strict=True)
    if next(rows, None) != [f"Source ({source})", *nodes]:
        raise ValueError("unexpected CSV header")

    # Interior KCL gives (2 + R*SHUNT)*v[i] = v[i-1] + v[i+1].
    # Solve this recurrence with 2*cosh(theta) = 2 + R*SHUNT. Use asinh
    # to retain the small shunt term. Endpoint injections shift the two
    # boundary voltages by R*I, with opposite signs for Idrive.
    theta = 2 * math.asinh(math.sqrt(R * SHUNT) / 2)
    n = len(nodes)
    weights = [math.sinh(i * theta) / math.sinh(n * theta) for i in range(n)]
    for trial in range(POINTS):
        row = next(rows, None)
        if row is None or len(row) != n + 1:
            raise ValueError(f"missing or malformed trial {trial}")
        axis, *volts = map(float, row)
        expected_axis = (trial - POINTS // 2) * step
        if axis != expected_axis:
            raise ValueError(f"trial {trial} has axis {axis}, expected {expected_axis}")
        vin, current = (axis, 250e-6) if source == "Vdrive" else (0.75, axis)
        left, right = vin + R * (125e-6 - current), R * current
        for i, actual in enumerate(volts):
            expected = vin if i == 0 else left * weights[n - i] + right * weights[i]
            if not math.isclose(actual, expected, rel_tol=1e-10, abs_tol=1e-12):
                raise ValueError(
                    f"trial {trial} V({nodes[i]}) = {actual}, expected {expected} V"
                )
    if next(rows, None) is not None:
        raise ValueError(f"unexpected data after {POINTS} trials")


def run(binary, deck):
    start = perf_counter()
    proc = subprocess.run([binary, "--strict", "-"], input=deck, capture_output=True, timeout=30)
    elapsed = (perf_counter() - start) * 1000
    if proc.returncode or proc.stderr:
        detail = proc.stderr.decode(errors="replace").strip()
        raise ValueError(f"{binary} exited {proc.returncode}  {detail}".rstrip())
    return proc.stdout, elapsed


def measure(binaries, pairs, size, source):
    deck, nodes, step = ladder(size, source)
    times = [[], []]
    reference = None
    for pair in range(pairs + 1):
        for side in ((1, 0) if pair % 2 else (0, 1)):
            data, ms = run(binaries[side], deck)
            if reference is None:
                check(data, nodes, source, step)
                reference = data
            elif data != reference:
                index = next(i for i, (a, b) in enumerate(zip_longest(reference, data)) if a != b)
                line = reference.count(b"\n", 0, index) + 1
                raise ValueError(
                    f"{binaries[side]} differs from baseline at CSV line {line}, byte {index}"
                )
            if pair:
                times[side].append(ms)
    before, after = map(median, times)
    spread = [median(abs(x - middle) for x in samples)
              for samples, middle in zip(times, (before, after))]
    return (f"| {size} | {source} | {before:.3f} | {spread[0]:.3f} | "
            f"{after:.3f} | {spread[1]:.3f} | {before / after:.2f}× |")


def main():
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument("--baseline", type=Path, required=True)
    parser.add_argument("--candidate", type=Path, required=True)
    parser.add_argument(
        "--pairs", type=int, default=6, help="timed pairs per case, 1 to 20 (default 6)"
    )
    args = parser.parse_args()
    if not 1 <= args.pairs <= 20:
        parser.error("--pairs must be 1 to 20")
    binaries = (args.baseline.resolve(), args.candidate.resolve())
    results = []
    for size in (16, 256):
        for source in ("Vdrive", "Idrive"):
            try:
                results.append(measure(binaries, args.pairs, size, source))
            except (ValueError, OSError, csv.Error, subprocess.TimeoutExpired) as error:
                parser.exit(1, f"{size} unknowns, {source} failed  {error}\n")
    print(f"{POINTS} points, {args.pairs} timed pairs, medians and MAD in milliseconds")
    print("| Unknowns | Source | Baseline | MAD | Candidate | MAD | Speedup |")
    print("| ---: | --- | ---: | ---: | ---: | ---: | ---: |")
    print(*results, sep="\n")


if __name__ == "__main__":
    main()
