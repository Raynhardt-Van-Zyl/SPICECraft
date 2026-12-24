#!/usr/bin/env python3
"""Check coupled winding startup against a two-mode solution at every saved sample."""

import argparse
import csv
import io
import math
from pathlib import Path
import subprocess
import sys

DECK = Path(__file__).resolve().with_name("windings.cir")
BINARY = DECK.parents[2] / "target/release/spicecraft"
PARAMETERS = ".param coupling=0.9999 step=20n"
STUDY = (
    (0.9999, (20000, 5000, 1000, 100, 0.25, 0.125)),
    (0.999, (20000, 2000, 1000, 100)),
)
# Vary the floor while leaving TSTEP and the growth ceiling unchanged.
FLOORS = ((0.9999, (20, 5, 1, 0.25, 0.1, 0.05)),)
PROBES = ("V(p)", "V(s)", "I(L1)", "I(L2)")
HEADER = ["Time (s)", "V(p) (V)", "V(s) (V)", "I(L1) (A)", "I(L2) (A)"]
COUNTERS = (
    "attempted", "accepted", "rejected", "startup_rejections",
    "estimate_solves", "unavailable_estimates", "corner_solves",
)
R, L = 1000.0, 1e-3
Y = 1 / R + 1e-12  # Include the node shunt in both terminations.


def reference(t, k):
    """Return Vp, Vs, I1 and I2 for a 1 V drive and zero initial currents."""
    plus = math.exp(-t / (L * (1 + k) * Y))
    minus = math.exp(-t / (L * (1 - k) * Y))
    vp = (plus + minus) / (2 * R * Y)
    vs = (plus - minus) / (2 * R * Y)
    return vp, vs, 1 / R - Y * vp, -Y * vs


def read_stats(stderr):
    lines = stderr.splitlines()
    words = lines[0].split() if len(lines) == 2 and lines[1].startswith("estimate ") else []
    if words[:1] != ["transient"] or len(words) != len(COUNTERS) + 2:
        raise ValueError("expected one --tran-stats report")
    fields = dict(word.split("=", 1) for word in words[1:])
    if set(fields) != {*COUNTERS, "startup_at_minimum"}:
        raise ValueError("unexpected --tran-stats fields")
    counts = {key: int(fields[key]) for key in COUNTERS}
    minimum = fields["startup_at_minimum"]
    if (minimum not in ("true", "false") or min(counts.values()) < 0
            or counts["attempted"] != counts["accepted"] + counts["rejected"]
            or counts["startup_rejections"] > counts["rejected"]
            or counts["estimate_solves"] < 2 * counts["startup_rejections"]):
        raise ValueError("inconsistent --tran-stats report")
    if counts["unavailable_estimates"]:
        raise ValueError("startup estimate unavailable")
    return {**counts, "startup_at_minimum": minimum == "true"}


def summarize(trace, stderr, k, step_ps, stop=20e-9):
    stats = read_stats(stderr)
    rows = csv.reader(io.StringIO(trace), strict=True)
    if next(rows, None) != HEADER:
        raise ValueError(f"expected CSV columns {HEADER}")
    peaks = [0.0] * 4
    previous = -1.0
    first = first_i2 = None
    samples = 0
    for row in rows:
        if len(row) != len(HEADER):
            raise ValueError("incomplete probe row")
        t, vp, vs, i1, i2 = map(float, row)
        if not all(map(math.isfinite, (t, vp, vs, i1, i2))):
            raise ValueError("nonfinite sample")
        if t <= previous or (samples == 0 and t != 0):
            raise ValueError("expected increasing times starting at zero")
        if samples == 1:
            first, first_i2 = t, i2
        # Check probe orientation independently of integration accuracy.
        if max(abs(1 / R - Y * vp - i1), abs(Y * vs + i2)) > 1e-11:
            raise ValueError(f"current balance failed at {t} s")
        for j, (actual, expected) in enumerate(zip((vp, vs, i1, i2), reference(t, k))):
            peaks[j] = max(peaks[j], abs(actual - expected))
        previous = t
        samples += 1
    if first is None or previous != stop or samples != stats["accepted"] + 1:
        raise ValueError(f"expected time zero and all accepted intervals through {stop} s")
    peak_v, peak_i = max(peaks[:2]), max(peaks[2:])
    if peak_v > 10e-3 or peak_i > 10e-6:
        raise ValueError("error exceeds 1% of the 1 V or 1 mA drive scale")
    return {
        "coupling": k, "tstep_ps": step_ps, "first_ps": first * 1e12, **stats,
        "first_i2_uA": first_i2 * 1e6,
        "peak_vp_uV": peaks[0] * 1e6, "peak_vs_uV": peaks[1] * 1e6,
        "peak_i1_nA": peaks[2] * 1e9, "peak_i2_nA": peaks[3] * 1e9,
        "target_met": peak_v <= 4e-6 and peak_i <= 4e-9,
    }


def study(binary, reverse, sweep_minimum=False):
    deck = DECK.read_text(encoding="utf-8")
    if deck.count(PARAMETERS) != 1:
        raise ValueError(f"expected {PARAMETERS} in {DECK}")
    command = [binary.resolve(), "--strict", "--tran-stats"]
    for probe in PROBES:
        command.extend(["--tran-probe", probe])
    results = []
    if sweep_minimum:
        deck = deck.replace(".tran {step} 20n UIC", ".tran {step} 2u UIC")
    for magnitude, steps in (FLOORS if sweep_minimum else STUDY):
        k = -magnitude if reverse else magnitude
        for step in steps:
            tstep = 20000 if sweep_minimum else step
            case = deck.replace(PARAMETERS, f".param coupling={k} step={tstep}p")
            options = ["--tran-min-step", f"{step}e-12"] if sweep_minimum else []
            run = subprocess.run([*command, *options, "-"], input=case, encoding="utf-8",
                                 capture_output=True, timeout=30)
            if run.returncode:
                raise ValueError(f"spicecraft exited {run.returncode}  {run.stderr.strip()}")
            try:
                result = summarize(run.stdout, run.stderr, k, tstep, 2e-6 if sweep_minimum else 20e-9)
                if sweep_minimum:
                    result["minimum_ps"] = step
                if step in steps[-2:] and not result["target_met"]:
                    raise ValueError("fine trace exceeds 4 µV or 4 nA")
            except (ValueError, csv.Error) as error:
                parameter = "minimum" if sweep_minimum else "step"
                raise ValueError(f"k={k}, {parameter}={step} ps  {error}") from error
            results.append(result)
    return results


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=BINARY, help="path to spicecraft")
    parser.add_argument("--reverse", action="store_true", help="reverse coupling polarity")
    parser.add_argument("--csv", action="store_true", help="write the full summary as CSV")
    parser.add_argument("--sweep-minimum", action="store_true",
                        help="hold TSTEP at 20 ns and vary the minimum over a 2 µs run")
    args = parser.parse_args(argv)
    try:
        rows = study(args.binary, args.reverse, args.sweep_minimum)
    except (OSError, ValueError, subprocess.TimeoutExpired) as error:
        parser.exit(1, f"Winding study failed  {error}\n")

    varied = "the minimum step" if args.sweep_minimum else "TSTEP"
    if any(row["startup_at_minimum"] for row in rows):
        print("Caution  The first interval at the minimum step skipped its half-step check. "
              f"Compare peak errors as {varied} decreases.", file=sys.stderr)
    if args.csv:
        writer = csv.DictWriter(sys.stdout, fieldnames=list(rows[0]), lineterminator="\n")
        writer.writeheader()
        writer.writerows(rows)
        return

    if args.sweep_minimum:
        print("TSTEP fixed at 20 ns over 2 µs. Floor is the configured minimum step.")
    heading = "floor" if args.sweep_minimum else "TSTEP"
    print("Steps in ps, first I2 in µA, peak errors in µV and nA. Target 4 µV and 4 nA.")
    print(f"      k    {heading}    first  accept reject   min  first I2        Vp        Vs        I1        I2  target")
    for row in rows:
        setting = row["minimum_ps"] if args.sweep_minimum else row["tstep_ps"]
        minimum = "yes" if row["startup_at_minimum"] else "no"
        status = "pass" if row["target_met"] else "refine"
        print(f"{row['coupling']:7.4f} {setting:8g} {row['first_ps']:8.4g} "
              f"{row['accepted']:7} {row['rejected']:6} {minimum:>5} "
              f"{row['first_i2_uA']:9.3f} {row['peak_vp_uV']:9.3f} {row['peak_vs_uV']:9.3f} "
              f"{row['peak_i1_nA']:9.3f} {row['peak_i2_nA']:9.3f}  {status}")


if __name__ == "__main__":
    # A redirected output on Windows cannot hold every character by default.
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(encoding="utf-8")
    main()
