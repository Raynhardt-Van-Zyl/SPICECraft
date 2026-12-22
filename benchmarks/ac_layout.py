#!/usr/bin/env python3
"""Interleaved end-to-end AC CLI benchmark. Use two release executable paths."""
import argparse
import cmath
import math
import subprocess
from pathlib import Path
from statistics import median
from time import perf_counter

POINTS, STEP = 65, 128
ATOL, RTOL = 1e-10, 1e-8


def ladder(n, floating, start):
    # One source branch plus n-1 node voltages. Normalize RC by the ladder length
    # squared so the output remains measurable on the same frequency grid.
    count = n - 2 - floating
    ref = "ref" if floating else "0"
    nodes = ["n0", "ref"] if floating else ["n0"]
    lines = ["* RC ladder", f"Vin n0 {ref} AC 1 17"]
    for i in range(1, count + 1):
        nodes.append(f"n{i}")
        lines.extend([f"R{i} n{i-1} n{i} {1000 + i % 3}",
                      f"C{i} n{i} {ref} {1e-6 / count**2:.15e}"])
    lines.extend([f".AC LIN {POINTS} {start} {start + STEP * (POINTS - 1)}", ".END", ""])
    return "\n".join(lines).encode(), nodes


def run(exe, deck, warmup):
    rss = "-"
    t0 = perf_counter()
    with subprocess.Popen([exe, "-"], stdin=subprocess.PIPE, stdout=subprocess.PIPE) as p:
        p.stdin.write(deck)
        p.stdin.close()
        if warmup:
            # Sample the CLI's own Linux high-water mark during CSV output.
            p.stdout.peek(1)
            try:
                status = Path(f"/proc/{p.pid}/status").read_text()
                rss = f"{int(status.split('VmHWM:')[1].split()[0]) / 1024:.2f}"
            except (OSError, IndexError, ValueError):
                pass
        data = p.stdout.read()
        if p.wait():
            raise SystemExit(f"{exe} exited with {p.returncode}")
    return data, (perf_counter() - t0) * 1000, rss


def phasors(data, nodes, start):
    header = "Frequency (Hz)" + "".join(f",{n}_mag (V),{n}_phase (deg)" for n in nodes)
    rows = data.splitlines()
    if len(rows) != POINTS + 1 or rows[0] != header.encode():
        raise SystemExit("Unexpected AC axes or row count")
    values = []
    for i, row in enumerate(rows[1:]):
        hz, *pairs = map(float, row.split(b","))
        if hz != start + i * STEP or len(pairs) != 2 * len(nodes):
            raise SystemExit(f"Unexpected frequency or row width at sample {i}")
        if not all(map(math.isfinite, pairs)) or min(pairs[::2]) < 0:
            raise SystemExit(f"Invalid magnitude or phase at {hz} Hz")
        values.extend(cmath.rect(m, math.radians(p)) for m, p in zip(pairs[::2], pairs[1::2]))
    return values


def compare(paths, repeats, n, floating):
    start = 0 if n == 512 else 1  # Include a DC point that can change the pattern.
    deck, nodes = ladder(n, floating, start)
    label = f"{n:4} {'floating' if floating else 'grounded'} {start:2}"
    times, peaks, checked = [[], []], [], []
    worst = 0.
    for pair in range(repeats + 1):  # One untimed pair, then alternate AB and BA.
        for side in ([1, 0] if pair % 2 else [0, 1]):
            data, ms, peak = run(paths[side], deck, pair == 0)
            if pair:
                times[side].append(ms)
            else:
                peaks.append(peak)
            if data in checked:  # Byte-identical to a fully validated trace.
                continue
            values = phasors(data, nodes, start)
            if not checked:
                reference = values
            else:
                for k, (a, b) in enumerate(zip(reference, values, strict=True)):
                    error = abs(b - a)
                    if error > ATOL + RTOL * abs(a):
                        row, col = divmod(k, len(nodes))
                        raise SystemExit(f"{label} {paths[side]} {nodes[col]} at "
                                         f"{start + row*STEP} Hz: {a} vs {b}")
                    worst = max(worst, error)
            if len(checked) < 2:
                checked.append(data)
    old, new = map(median, times)
    spreads = [median(abs(t - m) for t in series)
               for series, m in zip(times, (old, new))]
    print(f"{label} {old:9.2f} {new:9.2f} {old/new:7.3f}x "
          f"{spreads[0]:7.2f} {spreads[1]:7.2f} "
          f"{peaks[0]:>7} {peaks[1]:>7} {worst:10.3g}", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before")
    parser.add_argument("after")
    parser.add_argument("--pairs", type=int, default=6)
    args = parser.parse_args()
    if args.pairs < 2:
        parser.error("use at least two measured pairs")
    print(f"{POINTS} frequencies, {args.pairs} pairs, CLI medians including CSV, "
          f"warmup VmHWM (MiB), |ΔV| <= {ATOL:g} + {RTOL:g} |V|")
    print("   N return   f0    old_ms    new_ms  speedup old_MAD new_MAD old_MiB new_MiB   max_|ΔV|")
    for size in (32, 99, 100, 101, 256, 512, 1024):
        for floating in ([False, True] if size >= 100 else [False]):
            compare([args.before, args.after], args.pairs, size, floating)
