#!/usr/bin/env python3
"""Measure RC charge errors around a known analog switch threshold.

python3 -B benchmarks/switch_events.py --binary target/release/spicecraft
Add --baseline PATH to include the old behavior or --ngspice PATH to run
an independent fine-step reference. Only the candidate must meet the error
budget. All builds must return finite, ordered traces with valid step counts.
"""
import argparse
import csv
import math
from pathlib import Path
import re
import subprocess
import tempfile

CROSSING = 105e-9
SUPPLY = 10.0
C = 1e-9
ON, OFF, SHUNT = 1.0, 1e-12, 1e-12
STOPS = ("105.01n", "105.1n")


def circuit(falling):
    control, vt, load = ("0 g", "-0.525", "1") if falling else ("g 0", "0.525", "100k")
    return f"""* Gate ramp crossing a threshold at 105 ns
Vs vdd 0 10
Vg g 0 PWL(0 0 200n 1)
S1 vdd out {control} SW1
.model SW1 SW(RON=1 ROFF=1e12 VT={vt})
R1 out 0 {load}
C1 out 0 1n
"""


def voltage(time, falling):
    before, after, load = (ON, OFF, 1.0) if falling else (OFF, ON, 1e-5)
    initial = SUPPLY * before / (before + load + SHUNT)
    rate = (after + load + SHUNT) / C
    final = SUPPLY * after / (after + load + SHUNT)
    return initial + (initial - final) * math.expm1(-rate * max(0., time - CROSSING))


def spicecraft(binary, falling, step, stop):
    deck = circuit(falling) + f".tran {step} {stop}\n.end\n"
    run = subprocess.run([binary, "--strict", "--tran-stats", "-"], input=deck,
                         text=True, capture_output=True, timeout=30, check=True)
    counts = re.match(r"^transient attempted=(\d+) accepted=(\d+) rejected=(\d+) ", run.stderr)
    if not counts:
        raise ValueError(f"Missing step statistics for {binary}  {run.stderr}")
    attempted, accepted, rejected = map(int, counts.groups())
    rows = csv.reader(run.stdout.splitlines())
    if next(rows, None) != ["Time (s)", "vdd", "g", "out"]:
        raise ValueError("Unexpected node columns")
    last, peak, end, n = -1., 0., 0., 0
    for row in rows:
        t, supply, gate, end = map(float, row)
        if not all(map(math.isfinite, (t, supply, gate, end))):
            raise ValueError(f"Nonfinite row {row}")
        if t <= last or (n == 0 and t != 0.) or abs(supply - SUPPLY) > 1e-10 or abs(gate - t / 200e-9) > 1e-10:
            raise ValueError(f"Unexpected time or source voltage {row}")
        last = t
        peak = max(peak, abs(end - voltage(t, falling)))
        n += 1
    if n != accepted + 1 or attempted != accepted + rejected or not math.isclose(
            last, float(stop[:-1]) * 1e-9, rel_tol=1e-14):
        raise ValueError(f"Incomplete trace or inconsistent statistics for {binary}")
    return end, peak, accepted, rejected


def reference(binary, falling, maximum):
    deck = circuit(falling) + f".tran 2n 105.2n 0 {maximum}\n"
    for i, stop in enumerate(STOPS):
        deck += f".meas tran sample{i} FIND v(out) AT={stop}\n"
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / "switch.cir"
        path.write_text(deck + ".end\n", encoding="ascii")
        run = subprocess.run([binary, "-n", "-b", path], cwd=tmp, capture_output=True,
                             text=True, timeout=60, check=True)
    for i, stop in enumerate(STOPS):
        match = re.search(rf"^sample{i}\s*=\s*(\S+)", run.stdout, re.MULTILINE)
        if not match or not math.isfinite(value := float(match[1])):
            raise ValueError(f"Missing ngspice sample at {stop}")
        yield value


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=Path("target/release/spicecraft"))
    parser.add_argument("--baseline", type=Path)
    parser.add_argument("--ngspice", type=Path)
    args = parser.parse_args()
    failures = []
    print("| Edge | Build | Step | Stop | Exact V | Final V | Peak error (mV) | Accepted | Rejected |")
    print("| --- | --- | --- | --- | ---: | ---: | ---: | ---: | ---: |")
    for falling in (False, True):
        edge = "off" if falling else "on"
        for stop in STOPS:
            exact = voltage(float(stop[:-1]) * 1e-9, falling)
            for step in ("2n", "1.7n", "0.5n"):
                for name, binary in (("baseline", args.baseline), ("candidate", args.binary)):
                    if binary is None:
                        continue
                    end, peak, accepted, rejected = spicecraft(binary.resolve(), falling, step, stop)
                    print(f"| {edge} | {name} | {step} | {stop} | {exact:.8f} | {end:.8f} | "
                          f"{peak * 1000:.5f} | {accepted} | {rejected} |")
                    if name == "candidate" and peak > 6e-4:
                        failures.append(f"{edge} at {step}, {stop} exceeded 0.6 mV")
    if args.ngspice:
        print("\n| Edge | ngspice maximum step | 105.01 ns (V) | 105.1 ns (V) |")
        print("| --- | --- | ---: | ---: |")
        for falling in (False, True):
            for maximum in ("1p", "0.25p"):
                first, second = reference(args.ngspice.resolve(), falling, maximum)
                print(f"| {'off' if falling else 'on'} | {maximum} | {first:.8f} | {second:.8f} |")
                for stop, value in zip(STOPS, (first, second)):
                    if abs(value - voltage(float(stop[:-1]) * 1e-9, falling)) > 1.1e-3:
                        failures.append(f"ngspice at {maximum}, {stop} exceeded 1.1 mV")
    if failures:
        raise SystemExit("\n".join(failures))


if __name__ == "__main__":
    main()
