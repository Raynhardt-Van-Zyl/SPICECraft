"""Run paired AC CLI measurements after independent CSV and phasor checks."""

import argparse
import csv
import math
import subprocess
from itertools import zip_longest
from pathlib import Path
from statistics import median
from time import perf_counter

WORKERS = (1, 4)


def check_field(label, hz, value, target, source):
    # Node phases are exported in degrees, phase probes in radians. Compare
    # principal arguments on the short arc across the ±pi discontinuity.
    angle = label.endswith(("(deg)", "(rad)"))
    distance = abs(value - target)
    scale = max(abs(value), abs(target))
    if angle and scale <= math.pi:
        distance = min(distance, math.tau - distance)
    if not math.isfinite(distance) or distance > max(2e-10, 1e-8 * scale):
        unit = "rad" if angle else label.rsplit("(", 1)[-1].rstrip(")")
        raise ValueError(f"{label} at {hz} Hz gave {value} {unit}, "
                         f"expected {target} {unit} from {source}")


def verify_csv(data, header, expected_rows, baseline=None):
    """Compare each build to its circuit solution and optionally to its peer."""
    def records(raw):
        rows = csv.reader(raw.decode("ascii").splitlines(), strict=True)
        if next(rows, None) != header:
            raise ValueError("unexpected CSV header")
        return rows

    def read(rows, hz):
        row = next(rows, None)
        if row is None or len(row) != len(header) or float(row[0]) != hz:
            raise ValueError(f"missing or malformed row at {hz} Hz")
        return [math.radians(float(raw)) if name.endswith("(deg)") else float(raw)
                for name, raw in zip(header[1:], row[1:], strict=True)]

    rows = records(data)
    previous = records(baseline) if baseline is not None else None
    for hz, expected in expected_rows:
        values = read(rows, hz)
        for label, value, target in zip(header[1:], values, expected, strict=True):
            check_field(label, hz, value, target, "circuit")
        if previous is not None:
            for label, value, target in zip(header[1:], values, read(previous, hz), strict=True):
                check_field(label, hz, value, target, "baseline")
    if next(rows, None) is not None or (previous is not None and next(previous, None) is not None):
        raise ValueError("extra CSV records")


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


def preflight(binaries, count, make_deck, probe_columns, verify, compare_phasors=False):
    deck = make_deck(count)
    for probes in (probe_columns, ()):
        references = [None, None]
        for workers in WORKERS:
            for side, binary in enumerate(binaries):
                data, _ = invoke(binary, deck, workers, probes, references[side])
                if references[side] is None:
                    verify(data, count, probes, baseline=references[0])
                    references[side] = data
                    if not compare_phasors:
                        references[1] = data
    return deck, references  # Keep the full node outputs for warmups and timing.


def measure(binaries, pairs, deck, references, workers):
    times = [[], []]
    for pair in range(pairs + 1):
        for side in ((1, 0) if pair % 2 else (0, 1)):
            _, elapsed = invoke(binaries[side], deck, workers, reference=references[side])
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
    parser.add_argument("--compare-phasors", action="store_true",
                        help="allow cross-build differences up to 1e-8 relative or 2e-10 "
                             "absolute in V, A or rad. Each build must reproduce its CSV bytes")
    args = parser.parse_args()
    if not 1 <= args.pairs <= 20:
        parser.error("--pairs must be 1 to 20")
    binaries = args.baseline.resolve(), args.candidate.resolve()
    cases = {}
    results = []
    try:
        for count in counts:
            cases[count] = preflight(binaries, count, make_deck, probe_columns, verify,
                                     args.compare_phasors)
        for count, (deck, references) in cases.items():
            for workers in WORKERS:
                stats = measure(binaries, args.pairs, deck, references, workers)
                results.append(f"| {count} | {size(count)} | {workers} | {stats} |")
    except (OSError, ValueError, csv.Error, subprocess.TimeoutExpired) as error:
        parser.exit(1, f"{count} {name} failed  {error}\n")

    if args.compare_phasors:
        print("Compared phasors across builds and exact CSV bytes within each build")
    pairs = "pair" if args.pairs == 1 else "pairs"
    print(f"{points} points, {args.pairs} timed {pairs}, medians and MAD in milliseconds")
    print(f"| {name} | AC unknowns | Workers | Baseline | MAD | Candidate | MAD | Speedup |")
    print("| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
    print(*results, sep="\n")
