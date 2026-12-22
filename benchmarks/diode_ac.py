#!/usr/bin/env python3
"""Compare two release SPICECraft CLIs on forward-biased diode AC sweeps.

python3 -B benchmarks/diode_ac.py --baseline PATH --candidate PATH --pairs 6

Check both worker counts and binaries against the same CSV bytes before
timing. Validate every node magnitude and phase, plus a separate untimed
probe run for the signed supply current and phase in radians. Timed pairs
alternate order and include process startup, DC bias, AC and full node CSV.
The 34-unknown control stays below the 100-unknown sparse threshold.
The 258- and 514-unknown cases include one hidden anode per diode.
"""
import argparse
import cmath
import csv
import math
import subprocess
from itertools import zip_longest
from pathlib import Path
from statistics import median
from time import perf_counter

BRANCHES = (16, 128, 256)
WORKERS = (1, 4)
POINTS = 65
STEP_HZ = 1_000_000
PROBES = (("IR(Vdrive)", "A"), ("II(Vdrive)", "A"),
          ("IP(Vdrive)", "rad"), ("VP(n0)", "rad"))
DRIVE = cmath.rect(1, math.radians(30))
VT = 1.380649e-23 * 300.15 / 1.602176634e-19
GMIN = 1e-12


def make_deck(count):
    # One shared source, alternating loads. Each RS adds a private AC
    # junction unknown in addition to the external terminal voltage.
    lines = ["* Loaded diode bank", "Vdrive src 0 DC 1 AC 1 30"]
    for i in range(count):
        lines.extend([f"R{i} src n{i} {1 + i % 2}k", f"D{i} n{i} 0 DS"])
    lines.extend([".model DS D(IS=1n RS=22 CJO=47p VJ=1 M=.5 TT=12n)",
                  f".ac lin {POINTS} 0 {(POINTS - 1) * STEP_HZ}", ".end", ""])
    return "\n".join(lines).encode("ascii")


def junction(r):
    # DC KCL at the terminal includes its shunt. Bisect in junction volts
    # below FC * VJ = 0.5 V, where Cdep = CJO / sqrt(1 - Vj / VJ).
    lo, hi = 0., 0.5
    for _ in range(60):
        v = (lo + hi) / 2
        current = 1e-9 * math.expm1(v / VT)
        terminal = v + 22 * current
        if (1 - terminal) / r > current + GMIN * terminal:
            lo = v
        else:
            hi = v
    if abs((1 - terminal) / r - current - GMIN * terminal) > 1e-15:
        raise ValueError("invalid reference bias")
    slope = (current + 1e-9) / VT
    return slope, 47e-12 / math.sqrt(1 - v) + 12e-9 * slope


def verify(data, count, probes):
    rows = csv.reader(data.decode("ascii").splitlines(), strict=True)
    header = ["Frequency (Hz)"]
    if probes:
        header.extend(f"{expr} ({unit})" for expr, unit in PROBES)
    else:
        for node in ["src", *(f"n{i}" for i in range(count))]:
            header.extend([f"{node}_mag (V)", f"{node}_phase (deg)"])
    if next(rows, None) != header:
        raise ValueError("unexpected CSV header")

    loads = [(r, *junction(r)) for r in (1000., 2000.)]
    for index in range(POINTS):
        row = next(rows, None)
        hz = index * STEP_HZ
        if row is None or len(row) != len(header) or float(row[0]) != hz:
            raise ValueError(f"missing or malformed row at {hz} Hz")
        outputs = []
        supply = -GMIN * DRIVE
        for r, g, c in loads:
            # The hidden junction has no gmin. Reduce its series resistor
            # analytically, then recover current into the source's first pin.
            y = complex(g, math.tau * hz * c)
            out = DRIVE / (1 + r * (GMIN + y / (1 + 22 * y)))
            outputs.append(out)
            supply -= (count // 2) * (DRIVE - out) / r
        if probes:
            expected = [supply.real, supply.imag, cmath.phase(supply), cmath.phase(outputs[0])]
        else:
            expected = [abs(DRIVE), cmath.phase(DRIVE)]
            pair = [x for v in outputs for x in (abs(v), cmath.phase(v))]
            expected.extend(pair * (count // 2))
        for name, raw, target in zip(header[1:], row[1:], expected, strict=True):
            actual = float(raw)
            if not probes and name.endswith("(deg)"):
                actual = math.radians(actual)
            if not math.isclose(actual, target, rel_tol=1e-8, abs_tol=2e-10):
                raise ValueError(f"{name} at {hz} Hz gave {actual}, expected {target} "
                                 "(phases compared in radians)")
    if next(rows, None) is not None:
        raise ValueError(f"extra data after {POINTS} rows")


def invoke(binary, deck, workers, probes=False, reference=None):
    cmd = [binary, "--strict", "--workers", str(workers)]
    if probes:
        for expr, _ in PROBES:
            cmd.extend(["--ac-probe", expr])
    start = perf_counter()
    proc = subprocess.run([*cmd, "-"], input=deck, capture_output=True, timeout=30)
    elapsed = 1000 * (perf_counter() - start)
    context = f"{binary} --workers {workers} {'probe' if probes else 'node'} CSV"
    if proc.returncode or proc.stderr:
        detail = proc.stderr.decode(errors="replace").strip()
        raise ValueError(f"{context} exited {proc.returncode}  {detail}".rstrip())
    if reference is not None and proc.stdout != reference:
        offset = next(i for i, (a, b) in enumerate(zip_longest(reference, proc.stdout)) if a != b)
        line = reference.count(b"\n", 0, offset) + 1
        raise ValueError(f"{context} differs from baseline at CSV line {line}, byte {offset}")
    return proc.stdout, elapsed


def preflight(binaries, count):
    deck = make_deck(count)
    for probes in (True, False):
        reference = None
        for workers in WORKERS:
            for binary in binaries:
                data, _ = invoke(binary, deck, workers, probes, reference)
                if reference is None:
                    verify(data, count, probes)
                    reference = data
    return deck, reference  # The final pass checked full node output.


def measure(binaries, pairs, deck, reference, workers):
    times = [[], []]
    for pair in range(pairs + 1):
        for side in ((1, 0) if pair % 2 else (0, 1)):
            _, elapsed = invoke(binaries[side], deck, workers, reference=reference)
            if pair:  # Discard a warmup pair for this worker count.
                times[side].append(elapsed)
    before, after = map(median, times)
    mad = [median(abs(x - center) for x in samples)
           for samples, center in zip(times, (before, after))]
    return f"{before:.3f} | {mad[0]:.3f} | {after:.3f} | {mad[1]:.3f} | {before / after:.2f}×"


def main():
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--baseline", type=Path, required=True)
    parser.add_argument("--candidate", type=Path, required=True)
    parser.add_argument("--pairs", type=int, default=6, help="timed pairs per row (1 to 20)")
    args = parser.parse_args()
    if not 1 <= args.pairs <= 20:
        parser.error("--pairs must be 1 to 20")
    binaries = args.baseline.resolve(), args.candidate.resolve()
    cases = {}
    results = []
    try:
        for count in BRANCHES:
            cases[count] = preflight(binaries, count)
        for count, (deck, reference) in cases.items():
            for workers in WORKERS:
                stats = measure(binaries, args.pairs, deck, reference, workers)
                results.append(f"| {count} | {2 * count + 2} | {workers} | {stats} |")
    except (OSError, ValueError, csv.Error, subprocess.TimeoutExpired) as error:
        parser.exit(1, f"{count} diodes failed  {error}\n")

    pairs = "pair" if args.pairs == 1 else "pairs"
    print(f"{POINTS} points, {args.pairs} timed {pairs}, medians and MAD in milliseconds")
    print("| Diodes | AC unknowns | Workers | Baseline | MAD | Candidate | MAD | Speedup |")
    print("| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
    print(*results, sep="\n")


if __name__ == "__main__":
    main()
