#!/usr/bin/env python3
"""Check the RC low-pass example against its transfer function and optionally plot it."""

import argparse
import cmath
import csv
import math
from pathlib import Path
import subprocess
import sys
from typing import NamedTuple

ROOT = Path(__file__).resolve().parents[2]
DECK = ROOT / "spice-core/examples/rc_lowpass.cir"
HEADER = ["Frequency (Hz)", "V(out) (V)", "VP(out) (rad)"]
R_OHM, C_F = 1000.0, 1e-6
CUTOFF_HZ = 1 / (math.tau * R_OHM * C_F)


class Sample(NamedTuple):
    hz: float
    volts: float
    radians: float


def ideal(hz):
    # The deck drives a 1 V phasor, so the output equals the voltage gain.
    response = 1 / (1 + 1j * math.tau * hz * R_OHM * C_F)
    return Sample(hz, abs(response), cmath.phase(response))


def simulate(binary, workers):
    command = [
        binary, "--strict", "--workers", str(workers),
        "--ac-probe", "V(out)", "--ac-probe", "VP(out)", DECK,
    ]
    # This small sweep fits in memory. A failing CLI can emit a valid prefix.
    result = subprocess.run(command, capture_output=True, encoding="utf-8")
    if result.returncode:
        raise ValueError(f"spicecraft exited {result.returncode}: {result.stderr.strip()}")

    rows = csv.reader(result.stdout.splitlines(), strict=True)
    header = next(rows, None)
    if header != HEADER:
        raise ValueError(f"expected CSV columns {HEADER}, got {header}")
    samples = []
    for index, row in enumerate(rows):
        if index >= 21:
            raise ValueError("unexpected rows after the 1 kHz endpoint")
        try:
            point = Sample(*map(float, row))
        except (TypeError, ValueError) as error:
            raise ValueError(f"invalid CSV row {index + 2}: {row}") from error
        if not all(map(math.isfinite, point)):
            raise ValueError(f"non-finite CSV row {index + 2}: {row}")

        # .AC DEC 10 10 1k gives 21 points including both endpoints.
        hz = 10 ** (1 + index / 10)
        if not math.isclose(point.hz, hz, rel_tol=1e-12):
            raise ValueError(f"row {index + 2}: expected {hz:g} Hz, got {point.hz:g} Hz")
        expected = ideal(hz)
        for column, value, target in zip(HEADER[1:], point[1:], expected[1:]):
            if abs(value - target) > 2e-9:
                raise ValueError(f"{hz:g} Hz: {column} is {value:.12g}, expected {target:.12g}")
        samples.append(point)
    if len(samples) != 21:
        raise ValueError(f"expected 21 samples, got {len(samples)}")
    return samples


def half_power(samples):
    """Interpolate magnitude and phase linearly in log frequency."""
    level = 1 / math.sqrt(2)
    for a, b in zip(samples, samples[1:]):
        if a.volts >= level > b.volts:
            fraction = (level - a.volts) / (b.volts - a.volts)
            hz = a.hz * (b.hz / a.hz) ** fraction
            phase = a.radians + fraction * (b.radians - a.radians)
            if not math.isclose(hz, CUTOFF_HZ, rel_tol=0.001):
                raise ValueError(f"cutoff {hz:g} Hz differs from {CUTOFF_HZ:g} Hz by over 0.1%")
            if abs(math.degrees(phase) + 45) > 0.05:
                raise ValueError(f"phase at cutoff is {math.degrees(phase):g}°, expected −45°")
            return Sample(hz, level, phase)
    raise ValueError("no falling half-power crossing")


def bode_svg(samples, cutoff):
    """Draw a Bode plot with a smooth ideal response and the actual sample locations."""
    def x(hz):
        return 84 + 378 * math.log10(hz / 10)

    ticks = (10, 20, 50, 100, 200, 500, 1000)
    reference = [ideal(10 ** (1 + i / 100)) for i in range(201)]
    parts = [f"""<svg xmlns="http://www.w3.org/2000/svg" width="880" height="580" viewBox="0 0 880 580">
<title>RC low-pass response with half-power cutoff at {cutoff.hz:.2f} Hz</title>
<style>
text {{font-family:system-ui,sans-serif; fill:#24354b; font-size:14px}}
.title {{font-size:26px; font-weight:bold}} .axis {{font-size:16px; font-weight:bold}}
.grid {{stroke:#dce3eb}} .curve {{stroke:#304b76; stroke-width:2; fill:none}}
circle {{fill:#098176; stroke:white; stroke-width:1.3}}
.cut {{stroke:#c15b22; stroke-dasharray:5 4; stroke-width:1.5}}
.accent {{fill:#a54816; font-weight:bold}}
</style>
<rect width="880" height="580" fill="white"/>
<text x="36" y="40" class="title">RC low-pass response</text>
<text x="36" y="66">1 kΩ  ·  1 µF  ·  1 V AC input</text>
<text x="840" y="40" text-anchor="end" class="title accent">{cutoff.hz:.2f} Hz</text>
<text x="840" y="66" text-anchor="end">Half-power cutoff</text>
<path d="M600 107h26" class="curve"/><text x="634" y="112">Ideal RC</text>
<circle cx="732" cy="107" r="5"/><text x="744" y="112">SPICECraft</text>"""]
    for top, label, step, measure, marker in [
        (136, "Gain (dB)", 3, lambda p: 20 * math.log10(p.volts), "−3.01 dB"),
        (350, "Phase (°)", 15, lambda p: math.degrees(p.radians), f"{math.degrees(cutoff.radians):.2f}°"),
    ]:
        def y(point):
            return top - 26 * measure(point) / step

        parts.append(f'<text x="84" y="{top - 24}" class="axis">{label}</text>')
        for hz in ticks:
            parts.append(f'<path class="grid" d="M{x(hz):.2f} {top}v156"/>')
        for i in range(7):
            pos = top + 26 * i
            parts.append(f'<path class="grid" d="M84 {pos}h756"/>')
            parts.append(f'<text x="70" y="{pos + 5}" text-anchor="end">{-step * i}</text>')
        line = " ".join(f"{x(p.hz):.2f},{y(p):.2f}" for p in reference)
        parts.append(f'<polyline class="curve" points="{line}"/>')
        parts.append(f'<path class="cut" d="M{x(cutoff.hz):.2f} {top}v156"/>')
        parts.append(f'<text class="accent" x="{x(cutoff.hz)+10:.2f}" y="{y(cutoff)-8:.2f}">{marker}</text>')
        for p in samples:
            parts.append(f'<circle cx="{x(p.hz):.2f}" cy="{y(p):.2f}" r="4.6"/>')
    for hz in ticks:
        parts.append(f'<text x="{x(hz):.2f}" y="532" text-anchor="middle">{hz}</text>')
    parts.append('<text x="462" y="564" class="axis" text-anchor="middle">Frequency (Hz)</text></svg>')
    return "\n".join(parts)


def main(argv=None):
    # Redirected output on Windows uses a legacy encoding that lacks some characters.
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(encoding="utf-8")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/release/spicecraft")
    parser.add_argument("--workers", type=int, default=1)
    parser.add_argument("--svg", type=Path, help="write a Bode plot after all checks pass")
    args = parser.parse_args(argv)
    try:
        samples = simulate(args.binary.resolve(), args.workers)
        cutoff = half_power(samples)
        if args.svg:
            args.svg.write_text(bode_svg(samples, cutoff), encoding="utf-8")
    except (OSError, ValueError, csv.Error) as error:
        parser.exit(1, f"RC check failed: {error}\n")

    print(f"PASS  {len(samples)} AC samples from 10 Hz to 1 kHz")
    print(f"Cutoff  {cutoff.hz:.3f} Hz  (ideal {CUTOFF_HZ:.3f} Hz)")
    print(f"Half power  {cutoff.volts:.6f} V at {math.degrees(cutoff.radians):.3f}°  (ideal −45°)")
    print(f"100 Hz  {samples[10].volts:.6f} V at {math.degrees(samples[10].radians):.3f}°")
    dv = max(abs(p.volts - ideal(p.hz).volts) for p in samples)
    dp = max(abs(p.radians - ideal(p.hz).radians) for p in samples)
    print(f"Maximum sample errors  {dv:.2e} V and {dp:.2e} rad")


if __name__ == "__main__":
    main()
