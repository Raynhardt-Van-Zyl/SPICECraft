#!/usr/bin/env python3
"""Check ordered CLI sweeps before reporting end-to-end wall times."""

import argparse
import csv
import hashlib
import io
import math
import os
import platform
import subprocess
import time
from pathlib import Path
from statistics import median
from typing import NamedTuple


WORKERS = (1, 2, 4)


class Case(NamedTuple):
    name: str
    deck: bytes
    nodes: int  # Non-ground nodes. Each deck adds one voltage source unknown.
    axis: range
    header: list


def ladder(name, sections, step):
    axis = range(1, 1026, step)
    lines = ["* RC ladder", "Vdrive n0 0 AC 1"]
    for k in range(1, sections + 1):
        lines.extend([f"R{k} n{k-1} n{k} 1k", f"C{k} n{k} 0 1n"])
    lines.extend([f".AC LIN {len(axis)} {axis[0]} {axis[-1]}", ".END", ""])
    header = ["Frequency (Hz)"]
    for k in range(sections + 1):
        header.extend([f"n{k}_mag (V)", f"n{k}_phase (deg)"])
    return Case(name, "\n".join(lines).encode(), sections + 1, axis, header)


def diode_bank(step):
    axis = range(100, 2149, step)
    lines = ["* Diode bank", ".PARAM MV=500", "Vdrive n0 0 DC {MV * 1m}",
             ".MODEL DM D(IS=1e-14 N=1.2)"]
    for k in range(1, 17):
        lines.extend([f"R{k} n0 n{k} {100*k}", f"D{k} n{k} 0 DM"])
    lines.extend([f".STEP PARAM MV {axis[0]} {axis[-1]} {step}", ".END", ""])
    header = ["Parameter (MV)"] + [f"n{k}" for k in range(17)]
    return Case("param-diodes", "\n".join(lines).encode(), 17, axis, header)


def validate(case, output, reference):
    reader = csv.reader(io.StringIO(output.decode()), strict=True)
    header = next(reader, None)
    if header != case.header:
        raise ValueError(f"unexpected header {header!r}, expected {case.header!r}")
    rows = []
    for i, fields in enumerate(reader):
        if i >= len(case.axis) or len(fields) != len(header):
            raise ValueError(f"unexpected CSV shape at data row {i+1}")
        values = tuple(map(float, fields))
        if not all(map(math.isfinite, values)) or values[0] != case.axis[i]:
            raise ValueError(f"nonfinite value or unexpected coordinate at data row {i+1}")
        if reference is not None:
            for column, actual, expected in zip(header, values, reference[i]):
                if not math.isclose(actual, expected, rel_tol=1e-10, abs_tol=1e-12):
                    raise ValueError(
                        f"row {i+1}, {column}: {actual} vs {expected} with one worker"
                    )
        rows.append(values)
    if len(rows) != len(case.axis):
        raise ValueError(f"expected {len(case.axis)} data rows, got {len(rows)}")
    return rows


def measure(binary, case, smoke):
    times = {workers: [] for workers in WORKERS}
    baseline = reference = None
    # First round warms up every worker count. Rotate the launch order to
    # give each count two turns in each position over six measured rounds.
    for trial in range(1 if smoke else 7):
        offset = trial % len(WORKERS)
        for workers in WORKERS[offset:] + WORKERS[:offset]:
            command = [binary, "--workers", str(workers), "-"]
            start = time.perf_counter_ns()
            run = subprocess.run(command, input=case.deck, capture_output=True, timeout=120)
            elapsed_ms = (time.perf_counter_ns() - start) / 1e6
            context = f"{case.name}, {workers} worker(s), round {trial}"
            if run.returncode:
                raise SystemExit(f"{context}: exit {run.returncode}: {run.stderr.decode(errors='replace')}")
            # Exact copies inherit the complete validation of the first
            # one-worker run. Compare any changed output numerically.
            if run.stdout != baseline:
                try:
                    rows = validate(case, run.stdout, reference)
                except (ValueError, csv.Error) as error:
                    raise SystemExit(f"{context}: {error}") from error
                if baseline is None:
                    baseline, reference = run.stdout, rows
            if trial:
                times[workers].append(elapsed_ms)
    return times


def read_text(path):
    try:
        return Path(path).read_text(errors="replace").strip()
    except OSError:
        return ""


def environment(binary_digest):
    cpu = next((line.partition(":")[2].strip() for line in read_text("/proc/cpuinfo").splitlines()
                if line.startswith("model name")), platform.processor() or platform.machine())
    affinity = len(os.sched_getaffinity(0)) if hasattr(os, "sched_getaffinity") else "unknown"
    quota = read_text("/sys/fs/cgroup/cpu.max") or "unknown"
    try:
        rust = subprocess.check_output(["rustc", "--version"], text=True, stderr=subprocess.DEVNULL).strip()
    except (OSError, subprocess.CalledProcessError):
        rust = "unavailable"
    return [
        f"OS: {platform.system()} {platform.release()} {platform.machine()}",
        f"CPU: {cpu}, logical CPUs: {os.cpu_count()}, affinity: {affinity}, cpu.max: {quota}",
        f"Python: {platform.python_version()}, local compiler: {rust}",
        f"Binary SHA-256: {binary_digest}",
    ]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path, nargs="?", default=Path("target/release/spicecraft"))
    parser.add_argument("--smoke", action="store_true", help="short sweeps, parity checks only")
    args = parser.parse_args()
    binary = args.binary.resolve()
    binary_digest = hashlib.sha256(binary.read_bytes()).hexdigest()
    report = environment(binary_digest)
    cases = [ladder("ac-small", 1, 128), ladder("ac-ladder", 128, 64 if args.smoke else 1),
             diode_bank(64 if args.smoke else 1)]
    if not args.smoke:
        report.extend([
            "One warmup and six timed runs per worker count. All CSV parity checks passed.",
            "",
            "| Case | Nodes | Points | Expected solver | Workers | Median ms | MAD ms | Speedup |",
            "|---|---:|---:|---|---:|---:|---:|---:|",
        ])
    for case in cases:
        times = measure(binary, case, args.smoke)
        # Default SolverConfig selects sparse LU at 100 MNA unknowns.
        backend = "faer sparse" if case.nodes + 1 >= 100 else "nalgebra dense"
        label = f"{case.name} | {case.nodes} | {len(case.axis)} | {backend}"
        if args.smoke:
            report.append(f"PASS | {label} | workers 1, 2, 4")
            continue
        for workers, samples in times.items():
            center = median(samples)
            mad = median(abs(value - center) for value in samples)
            speedup = median(times[1]) / center
            report.append(f"| {label} | {workers} | {center:.3f} | {mad:.3f} | {speedup:.3f}x |")
    if binary_digest != hashlib.sha256(binary.read_bytes()).hexdigest():
        raise SystemExit("Binary changed during benchmark. Repeat with a fixed build.")
    print("\n".join(report))


if __name__ == "__main__":
    try:
        main()
    except (OSError, subprocess.TimeoutExpired) as error:
        raise SystemExit(str(error)) from error
