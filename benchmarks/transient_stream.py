"""Check transient probes against full CSV, KCL and a closed-form ramp response."""
import argparse
import math
from pathlib import Path
from struct import Struct
import subprocess
from tempfile import TemporaryDirectory, TemporaryFile

from ac_stream import high_water

# A ramp feeds one RC section and parallel independent divider loads. The
# source current accounts for every load, even those without an output probe.
LOADS = 28
GMIN = 1e-12
R = 1e3
C = 1e-8
ROW = Struct("<ddd")


def deck(stop):
    lines = [
        "* Ramp into a filter and divider loads",
        f"V1 in 0 PWL(0 0 {stop} 1)",
        "Rin in out 1k",
        "C1 out 0 10n",
    ]
    for i in range(LOADS):
        lines.extend([f"Ra{i} in tap{i} 1k", f"Rb{i} tap{i} 0 1k"])
    lines.extend([f".TRAN 1u {stop} 0 1u", ".END"])
    return "\n".join(lines) + "\n"


def measure(binary, path, stop, reference, selected):
    args = [str(binary), "--strict"]
    if selected:
        args.extend(["--tran-probe", "V(out)", "--tran-probe", "I(V1)"])
        header = "Time (s),V(out) (V),I(V1) (A)"
    else:
        header = "Time (s),in,out" + "".join(f",tap{i}" for i in range(LOADS))
    count, peak, last = 0, 0.0, -1.0
    with subprocess.Popen([*args, str(path)], stdout=subprocess.PIPE) as child:
        if child.stdout.readline().rstrip() != header.encode():
            raise SystemExit(f"Unexpected header from {args}")
        for line in child.stdout:
            if count % 256 == 0:
                peak = max(peak, high_water(child.pid))
            fields = line.split(b",")
            if len(fields) != (3 if selected else LOADS + 3):
                raise SystemExit(f"Invalid width at row {count}")
            t, a, b = map(float, fields[:3])
            if not all(map(math.isfinite, (t, a, b))) or t <= last or (count == 0 and t != 0):
                raise SystemExit(f"Invalid or unordered row {count}")
            if selected:
                previous = reference.read(ROW.size)
                if len(previous) != ROW.size:
                    raise SystemExit(f"Extra selected row {count}")
                expected_t, vin, vout = ROW.unpack(previous)
                if t != expected_t or a != vout:
                    raise SystemExit(f"Full and selected traces disagree at {t} s")
                tap = vin / (2 + GMIN * R)
                current = -(GMIN * vin + (vin - vout + LOADS * (vin - tap)) / R)
                if abs(current - b) > 1e-12:
                    raise SystemExit(f"Source current disagrees with KCL at {t} s")
            else:
                if abs(a - t / stop) > 1e-12:
                    raise SystemExit(f"Incorrect input ramp at {t} s")
                reference.write(ROW.pack(t, a, b))
            last = t
            count += 1
        if child.wait() or not math.isclose(last, stop, rel_tol=1e-13):
            raise SystemExit(f"Simulation failed or incomplete for {args}")
    if selected:
        if reference.read(1):
            raise SystemExit("Missing selected samples")
        gain = 1 / (1 + GMIN * R)
        tau = gain * R * C
        final = gain * (1 + tau / stop * math.expm1(-stop / tau))
        if abs(vout - final) > 1e-9:
            raise SystemExit(f"Expected {final} V at stop, got {vout} V")
    return count, f"{peak:.2f}" if peak else "unavailable"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    args = parser.parse_args()
    print("Duration (µs) | Samples | Full CSV MiB | Selected MiB")
    with TemporaryDirectory() as folder:
        path = Path(folder) / "ramp.cir"
        for micros in (1024, 8192, 32768):
            stop = float(f"{micros}e-6")
            path.write_text(deck(stop), encoding="ascii")
            with TemporaryFile() as reference:
                options = (args.binary.resolve(), path, stop, reference)
                _, full = measure(*options, selected=False)
                reference.seek(0)
                count, probes = measure(*options, selected=True)
            print(f"{micros} | {count} | {full} | {probes}", flush=True)


if __name__ == "__main__":
    main()
