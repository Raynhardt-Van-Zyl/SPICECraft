#!/usr/bin/env python3
"""Compare two release CLIs on fixed-grid linear transient filter banks."""

import argparse
import math
import resource
import subprocess
from pathlib import Path
from statistics import median
from time import perf_counter

STEPS = 192


def deck(n, mode):
    dt = 2.5e-7 if mode == "decimal" else 2.0**-22
    # A small drive keeps the ordinary voltage controller on the requested
    # grid. An explicit maximum step prevents growth and UIC startup probes.
    lines = ["* Transient factor reuse", "Vin in 0 1u"]
    for i in range((n - 2) // 2):
        lines.extend([f"L{i} in n{i} 1m", f"R{i} n{i} 0 1k", f"C{i} n{i} 0 1n"])
    if n % 2:
        lines.append("Rextra extra 0 1k")
    if mode == "changing":
        # Keep the coordinates fixed and change one coefficient every step.
        lines.append("Bshunt n0 0 I={time*V(n0)}")
    lines.extend([f".TRAN {dt} {STEPS * dt} 0 {dt} UIC", ".END", ""])
    return "\n".join(lines).encode(), dt


def child_cpu_time():
    usage = resource.getrusage(resource.RUSAGE_CHILDREN)
    return usage.ru_utime + usage.ru_stime


def run(binary, text, warmup):
    peak = "-"
    command = [binary, "--tran-probe", "V(n0)", "--tran-probe", "I(L0)", "-"]
    cpu = child_cpu_time()
    start = perf_counter()
    with subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
        proc.stdin.write(text)
        proc.stdin.close()
        if warmup:
            proc.stdout.peek(1)
            try:
                status = Path(f"/proc/{proc.pid}/status").read_text()
                peak = f"{int(status.split('VmHWM:')[1].split()[0]) / 1024:.2f}"
            except (OSError, IndexError, ValueError):
                pass
        output = proc.stdout.read()
        if proc.wait():
            raise SystemExit(f"{binary} exited with {proc.returncode}")
    return output, (perf_counter() - start) * 1000, (child_cpu_time() - cpu) * 1000, peak


def compare(binaries, n, mode, pairs):
    text, dt = deck(n, mode)
    reference = None
    timings = [[], []]
    costs = [[], []]
    peaks = []
    for pair in range(pairs + 1):
        for side in (pair % 2, 1 - pair % 2):
            data, ms, cpu, peak = run(binaries[side], text, pair == 0)
            if reference is None:
                rows = data.splitlines()
                if len(rows) != STEPS + 2 or rows[0] != b"Time (s),V(n0) (V),I(L0) (A)":
                    raise SystemExit(f"Unexpected grid or header: {n} {mode}")
                for i, row in enumerate(rows[1:]):
                    time, volts, amps = map(float, row.split(b","))
                    if not math.isclose(time, i * dt, rel_tol=1e-14) or not all(
                        map(math.isfinite, (volts, amps))
                    ):
                        raise SystemExit(f"Invalid sample: {row}")
                reference = data
            elif data != reference:
                raise SystemExit(f"Different time, voltage or current: {n} {mode}")
            if pair:
                timings[side].append(ms)
                costs[side].append(cpu)
            else:
                peaks.append(peak)
    a, b = map(median, timings)
    c, d = map(median, costs)
    spread = [median(abs(x - center) for x in samples)
              for samples, center in zip(timings, (a, b))]
    print(f"{n},{mode},{a:.3f},{b:.3f},{spread[0]:.3f},{spread[1]:.3f},"
          f"{a / b:.3f},{c:.3f},{d:.3f},{c / d:.3f},{peaks[0]},{peaks[1]}", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("symbolic", type=Path)
    parser.add_argument("numeric", type=Path)
    parser.add_argument("--pairs", type=int, default=7)
    args = parser.parse_args()
    if args.pairs <= 0:
        parser.error("--pairs must be positive")
    paths = (args.symbolic.resolve(), args.numeric.resolve())
    print("n,grid,symbolic_ms,numeric_ms,symbolic_mad,numeric_mad,speedup,"
          "symbolic_cpu_ms,numeric_cpu_ms,cpu_ratio,symbolic_mib,numeric_mib")
    compare(paths, 99, "decimal", args.pairs)
    for size in (100, 512, 1024):
        for grid in ("binary", "decimal", "changing"):
            compare(paths, size, grid, args.pairs)
