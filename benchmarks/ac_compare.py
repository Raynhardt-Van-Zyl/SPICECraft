"""Run paired AC CLI measurements after independent CSV and phasor checks."""

import argparse
import csv
import subprocess
from itertools import zip_longest
from pathlib import Path
from statistics import median
from time import perf_counter

WORKERS = (1, 4)


def invoke(binary, deck, workers, probes=(), reference=None):
    cmd = [binary, "--strict", "--workers", str(workers)]
    if probes:
        for expr, _ in probes:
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


def preflight(binaries, count, make_deck, probe_columns, verify):
    deck = make_deck(count)
    for probes in (probe_columns, ()):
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


def compare(description, name, counts, size, points, make_deck, probe_columns, verify):
    parser = argparse.ArgumentParser(description=description,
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
        for count in counts:
            cases[count] = preflight(binaries, count, make_deck, probe_columns, verify)
        for count, (deck, reference) in cases.items():
            for workers in WORKERS:
                stats = measure(binaries, args.pairs, deck, reference, workers)
                results.append(f"| {count} | {size(count)} | {workers} | {stats} |")
    except (OSError, ValueError, csv.Error, subprocess.TimeoutExpired) as error:
        parser.exit(1, f"{count} {name} failed  {error}\n")

    pairs = "pair" if args.pairs == 1 else "pairs"
    print(f"{points} points, {args.pairs} timed {pairs}, medians and MAD in milliseconds")
    print(f"| {name} | AC unknowns | Workers | Baseline | MAD | Candidate | MAD | Speedup |")
    print("| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
    print(*results, sep="\n")
