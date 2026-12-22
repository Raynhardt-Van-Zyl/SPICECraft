#!/usr/bin/env python3
"""Run python3 benchmarks/dc_source.py BEFORE AFTER [--pairs 6] with release binaries.

Measure CLI startup, stdin, parsing, solving and CSV output. Check each node
against an independent BEFORE .OP run (exact) and a loaded-divider calculation
(1e-10 relative or 1e-12 V absolute) outside the timer. Report median and median
absolute deviation (MAD) in milliseconds.
"""

import argparse
import csv
import math
import subprocess
from pathlib import Path
from statistics import median
from time import perf_counter


def run(binary, deck):
    start = perf_counter()
    proc = subprocess.run([binary, "-"], input=deck, capture_output=True)
    ms = (perf_counter() - start) * 1000
    if proc.returncode or proc.stderr:
        raise SystemExit(f"{binary} exit {proc.returncode}: {proc.stderr.decode(errors='replace')}")
    return proc.stdout, ms


def rows(data, header, count, label):
    table = csv.reader(data.decode().splitlines(), strict=True)
    if next(table, None) != header:
        raise SystemExit(f"{label}: unexpected CSV header")
    values = [list(map(float, row)) for row in table]
    if len(values) != count:
        raise SystemExit(f"{label}: expected {count} rows, got {len(values)}")
    for i, row in enumerate(values):
        if len(row) != len(header) or not all(map(math.isfinite, row)):
            raise SystemExit(f"{label}: invalid CSV width or number in row {i + 1}")
    return values


def check(nodes, actual, expected, label, *, exact=False):
    for name, a, b in zip(nodes, actual, expected):
        if a != b and (exact or not math.isclose(a, b, rel_tol=1e-10, abs_tol=1e-12)):
            raise SystemExit(f"{label}: {name} = {a}, expected {b}")


def measure(paths, pairs, n, target):
    # One voltage-source branch, src, tap and n-3 loaded outputs.
    leaves = [f"n{i}" for i in range(n - 3)]
    nodes = ["src", "tap", *leaves]
    loads = "".join(f"Ra{i} tap {node} 10k\nRb{i} {node} 0 20k\n"
                    for i, node in enumerate(leaves))

    def deck(v, current, analysis):
        return (f"Vdrive src 0 {v}\nIdrive 0 tap {current}\nIoffset tap 0 125u\n"
                f"Rin src tap 1k\nRload tap 0 1k\n{loads}{analysis}\n.END\n").encode()

    voltage = target == "Vdrive"
    scale = 16 if voltage else -16000  # -1 to +1 V or +1 to -1 mA
    axis = [k / scale for k in range(-16, 17)]
    sweep = deck(0.75, 0.00025, f".DC {target} {axis[0]} {axis[-1]} {1 / scale}")
    # Include the 1 pS diagonal shunt in each divider and the tap's KCL.
    ratio = 1 / (1 + 10000 * (1 / 20000 + 1e-12))
    conductance = 2e-3 + 1e-12 + len(leaves) * (1 - ratio) / 10000
    reference = []
    for x in axis:
        v, current = (x, 0.00025) if voltage else (0.75, x)
        tap = (v / 1000 + current - 125e-6) / conductance
        label = f"{n} unknowns, cold {target}={x}"
        data, _ = run(paths[0], deck(v, current, ".OP"))
        cold = rows(data, nodes, 1, label)[0]
        check(nodes, cold, [v, tap] + [tap * ratio] * len(leaves), label)
        reference.append(cold)

    times = [[], []]
    validated = None
    for pair in range(pairs + 1):  # Warm up both, then alternate launch order.
        for side in ((1, 0) if pair % 2 else (0, 1)):
            data, ms = run(paths[side], sweep)
            if pair:
                times[side].append(ms)
            if data != validated:  # Byte-identical runs inherit all checks.
                label = f"{paths[side]} {n} unknowns, {target}"
                trace = rows(data, [f"Source ({target})", *nodes], len(axis), label)
                for x, row, cold in zip(axis, trace, reference):
                    if row[0] != x:
                        raise SystemExit(f"{label}: axis {row[0]}, expected {x}")
                    check(nodes, row[1:], cold, f"{label}={x}", exact=True)
                validated = data
    before, after = map(median, times)
    mad = [median(abs(t - m) for t in series)
           for series, m in zip(times, (before, after))]
    return (f"{n:8} {target:7} {before:10.3f} {mad[0]:8.3f} "
            f"{after:10.3f} {mad[1]:8.3f} {before / after:8.3f}x")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path)
    parser.add_argument("after", type=Path)
    parser.add_argument("--pairs", type=int, default=6)
    args = parser.parse_args()
    if args.pairs < 1:
        parser.error("--pairs must be positive")
    binaries = (args.before.resolve(), args.after.resolve())
    results = [measure(binaries, args.pairs, size, source)
               for size in (99, 100, 512) for source in ("Vdrive", "Idrive")]
    print(f"33 rows, {args.pairs} alternating pairs after warmup, milliseconds")
    print("unknowns source      before      MAD      after      MAD    ratio")
    print(*results, sep="\n")
