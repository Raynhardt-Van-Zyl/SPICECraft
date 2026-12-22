#!/usr/bin/env python3
"""Check and time .STEP TEMP CLI sweeps with one, two and four workers.

python3 -B benchmarks/temperature.py target/release/spicecraft [--smoke]

The divider is the startup control. Loaded cases add a bank of forward
diodes behind individual temperature-dependent resistors. The clock includes
process startup, parsing, all DC trials and node CSV. One untimed run per
worker count verifies the circuit and warms the executable. Every measured
run must reproduce the one-worker CSV exactly.
"""

import argparse
import csv
import hashlib
import math
import subprocess
from itertools import permutations
from pathlib import Path
from statistics import median
from time import perf_counter_ns

from sweeps import WORKERS, environment

GMIN = 1e-12
K_OVER_Q = 1.380649e-23 / 1.602176634e-19
# Number of diode stages and temperature increment in degrees Celsius.
CASES = ((0, 20), (32, 0.5), (125, 2))


def fixture(stages, step, smoke):
    loads = [470 + 37 * i for i in range(stages)]
    lines = ["* Temperature-dependent divider and diode bank",
             "Vdrive src 0 1", "Rtop src ref 10k RT", "Rbot ref 0 20k",
             ".model RT R(TC1=1.7m TC2=2u TNOM=20)"]
    if stages:
        lines.append(".model DM D(IS=10f N=1.2 TNOM=25 EG=1.11 XTI=3)")
    for i, r in enumerate(loads):
        lines.extend([f"R{i} src v{i} {r} RT", f"D{i} v{i} 0 DM"])
    if smoke:
        axis = [27, 120, -40, 0, 60.5, -40, 27]
        lines.append(".STEP TEMP LIST " + " ".join(map(str, axis)))
    else:
        axis = [-40 + i * step for i in range(int(160 / step) + 1)]
        lines.append(f".STEP TEMP -40 120 {step}")
    lines.extend([".END", ""])
    return "\n".join(lines).encode("ascii"), loads, axis


def voltages(temp, loads):
    delta = temp - 20
    factor = 1 + 1.7e-3 * delta + 2e-6 * delta**2
    yield 1.0
    yield 1 / (1 + 10_000 * factor * (1 / 20_000 + GMIN))

    kelvin = temp + 273.15
    nvt = 1.2 * K_OVER_Q * kelvin
    saturation = (1e-14 * (kelvin / 298.15)**(3 / 1.2)
                  * math.exp(1.11 / (1.2 * K_OVER_Q) * (1 / 298.15 - 1 / kelvin)))
    for r in loads:
        # Load current decreases from 1/R to zero while diode plus shunt
        # current increases from zero. Bisect the unique crossing in volts.
        lo, hi = 0., 1.
        for _ in range(56):
            v = (lo + hi) / 2
            if (1 - v) / (r * factor) > saturation * math.expm1(v / nvt) + GMIN * v:
                lo = v
            else:
                hi = v
        yield (lo + hi) / 2


def verify(data, loads, axis):
    nodes = ["src", "ref", *(f"v{i}" for i in range(len(loads)))]
    rows = csv.reader(data.decode("ascii").splitlines(), strict=True)
    if next(rows, None) != ["Temperature (degC)", *nodes]:
        raise ValueError("unexpected temperature CSV header")
    for temp in axis:
        row = next(rows, None)
        if row is None or len(row) != len(nodes) + 1 or float(row[0]) != temp:
            raise ValueError(f"missing or malformed row for {temp} °C")
        for node, raw, target in zip(nodes, row[1:], voltages(temp, loads), strict=True):
            value = float(raw)
            tolerance = 1e-10 if node.startswith("v") else 1e-12
            if not math.isfinite(value) or abs(value - target) > tolerance:
                raise ValueError(f"{node} at {temp} °C gave {value} V, expected {target} V")
    if next(rows, None) is not None:
        raise ValueError("extra temperature CSV records")


def measure(binary, stages, step, rounds):
    deck, loads, axis = fixture(stages, step, rounds == 0)
    samples = {workers: [] for workers in WORKERS}
    reference = None
    orders = list(permutations(WORKERS))
    for trial in range(rounds + 1):
        order = WORKERS if not trial else orders[(trial - 1) % len(orders)]
        for workers in order:
            cmd = [binary, "--strict", "--workers", str(workers), "-"]
            start = perf_counter_ns()
            proc = subprocess.run(cmd, input=deck, capture_output=True, timeout=60)
            elapsed = (perf_counter_ns() - start) / 1e6
            label = f"{workers} worker(s), round {trial}"
            if proc.returncode or proc.stderr:
                detail = proc.stderr.decode(errors="replace").strip()
                raise ValueError(f"{label} exited {proc.returncode}  {detail}".rstrip())
            if reference is None:
                verify(proc.stdout, loads, axis)
                reference = proc.stdout
            elif proc.stdout != reference:
                raise ValueError(f"{label} changed the one-worker CSV bytes")
            if trial:
                samples[workers].append(elapsed)
    return len(axis), samples


def main():
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("binary", type=Path, nargs="?", default=Path("target/release/spicecraft"))
    parser.add_argument("--smoke", action="store_true", help="short unordered LIST, checks only")
    parser.add_argument("--no-sparse", action="store_true", help="omit the 128-unknown bank")
    parser.add_argument("--rounds", type=int, default=6, help="timed rounds per case (1 to 20)")
    args = parser.parse_args()
    if not 1 <= args.rounds <= 20:
        parser.error("--rounds must be 1 to 20")
    binary = args.binary.resolve()
    digest = hashlib.sha256(binary.read_bytes()).hexdigest()
    report = environment(digest)
    if not args.smoke:
        report.extend([
            f"One warmup and {args.rounds} timed runs per worker count. All CSV checks passed.",
            "| Diodes | DC unknowns | Points | Workers | Median ms | MAD ms | Speedup |",
            "|---:|---:|---:|---:|---:|---:|---:|",
        ])
    cases = CASES[:-1] if args.no_sparse else CASES
    for stages, step in cases:
        try:
            points, samples = measure(binary, stages, step, 0 if args.smoke else args.rounds)
        except (ValueError, csv.Error, subprocess.TimeoutExpired) as error:
            parser.exit(1, f"{stages} diodes failed  {error}\n")
        # Two shared nodes plus one voltage-source current unknown.
        label = f"{stages} | {stages + 3} | {points}"
        if args.smoke:
            report.append(f"PASS | {label} | workers 1, 2, 4")
            continue
        for workers, times in samples.items():
            center = median(times)
            mad = median(abs(t - center) for t in times)
            speedup = median(samples[1]) / center
            report.append(f"| {label} | {workers} | {center:.3f} | {mad:.3f} | {speedup:.2f}× |")
    if digest != hashlib.sha256(binary.read_bytes()).hexdigest():
        raise SystemExit("Binary changed during benchmark. Repeat with a fixed build.")
    print("\n".join(report))


if __name__ == "__main__":
    try:
        main()
    except OSError as error:
        raise SystemExit(str(error)) from error
