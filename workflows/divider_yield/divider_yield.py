#!/usr/bin/env python3
"""Verify seeded divider trials and report the fraction meeting an upper voltage limit."""

import argparse
import csv
import io
import math
from pathlib import Path
import subprocess
import sys

DECK = Path(__file__).resolve().with_name("divider.cir")
BINARY = DECK.parents[2] / "target/release/spicecraft"
HEADER = ["Trial", "Seed", "Tolerance", "V(out) (V)", "Upper limit (V)", "Pass"]


def divider_voltages(seed, tolerance):
    """Replay the deck's Vin, Rup, Rdown draws in sequential SplitMix64 order."""
    mask = (1 << 64) - 1

    def draw():
        nonlocal seed
        seed = (seed + 0x9E3779B97F4A7C15) & mask
        x = seed
        x = ((x ^ (x >> 30)) * 0xBF58476D1CE4E5B9) & mask
        x = ((x ^ (x >> 27)) * 0x94D049BB133111EB) & mask
        u = ((x ^ (x >> 31)) >> 11) / (1 << 53)
        return 1 + tolerance * (2 * u - 1)

    while True:
        vin, up, down = 10 * draw(), 1000 * draw(), 1000 * draw()
        if up <= 0 or down <= 0:
            raise ValueError("invalid resistor draw")
        # KCL at out includes the solver's 1 pS shunt to ground.
        yield (vin / up) / (1 / up + 1 / down + 1e-12)


def check_csv(text, runs, seed, tolerance, upper_limit):
    rows = csv.reader(io.StringIO(text), strict=True)
    if next(rows, None) != HEADER:
        raise ValueError(f"expected CSV columns {HEADER}")
    expected = divider_voltages(seed, tolerance)
    passed = 0
    low, high = math.inf, -math.inf
    for trial in range(runs):
        row = next(rows, None)
        if row is None or len(row) != len(HEADER):
            raise ValueError(f"missing or malformed trial {trial}")
        if row[0] != str(trial) or row[1] != str(seed):
            raise ValueError(f"incorrect trial number or seed at trial {trial}")
        if float(row[2]) != tolerance or float(row[4]) != upper_limit:
            raise ValueError(f"incorrect tolerance or upper limit at trial {trial}")
        volts, target = float(row[3]), next(expected)
        if not math.isfinite(volts) or not math.isclose(volts, target, rel_tol=1e-12, abs_tol=1e-12):
            raise ValueError(f"trial {trial} produced {volts} V, expected {target} V")
        meets_limit = volts <= upper_limit
        if row[5] != str(int(meets_limit)):
            raise ValueError(f"incorrect pass flag at trial {trial}")
        passed += meets_limit
        low, high = min(low, volts), max(high, volts)
    if next(rows, None) is not None:
        raise ValueError(f"unexpected data after {runs} trials")
    return passed, low, high


def main(argv=None):
    # Redirected output on Windows uses a legacy encoding that lacks some characters.
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(encoding="utf-8")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=BINARY)
    parser.add_argument("--workers", type=int, default=1)
    parser.add_argument("--runs", type=int, default=1024)
    parser.add_argument("--seed", type=int, default=42)
    parser.add_argument("--tolerance", type=float, default=0.05, help="fractional variation")
    parser.add_argument("--upper-limit", type=float, default=5.1, help="inclusive limit in volts")
    args = parser.parse_args(argv)
    command = [
        args.binary.resolve(), "--strict", "--workers", str(args.workers),
        "--monte-carlo", "out", "--runs", str(args.runs), "--seed", str(args.seed),
        "--tolerance", str(args.tolerance), "--upper-limit", str(args.upper_limit), DECK,
    ]
    try:
        result = subprocess.run(command, capture_output=True, encoding="utf-8")
        if result.returncode:
            raise ValueError(f"spicecraft exited {result.returncode}  {result.stderr.strip()}")
        passed, low, high = check_csv(
            result.stdout, args.runs, args.seed, args.tolerance, args.upper_limit
        )
    except (OSError, ValueError, csv.Error) as error:
        parser.exit(1, f"Divider study failed  {error}\n")

    unit = "trial" if args.runs == 1 else "trials"
    print(f"Verified {args.runs} {unit} with seed {args.seed} and ±{100 * args.tolerance:g}% variation")
    print(f"Yield   {passed / args.runs:.2%}  ({passed}/{args.runs} at or below {args.upper_limit} V)")
    print(f"V(out)  {low:.6f} to {high:.6f} V")


if __name__ == "__main__":
    main()
