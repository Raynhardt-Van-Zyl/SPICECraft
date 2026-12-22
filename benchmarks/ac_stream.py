"""Compare selected AC output to full CSV and sample CLI memory on Linux."""
import argparse
import math
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory

from ac_layout import ladder


def high_water(pid):
    try:
        status = Path(f"/proc/{pid}/status").read_text()
        return int(status.split("VmHWM:")[1].split()[0]) / 1024
    except (OSError, IndexError, ValueError):
        return 0.0


def measure(exe, path, nodes, workers, points, selected):
    command = [str(exe), "--strict", "--workers", str(workers)]
    name = nodes[-1]
    if selected:
        command.extend(["--ac-probe", f"V({name})", "--ac-probe", f"VP({name})"])
        header = f"Frequency (Hz),V({name}) (V),VP({name}) (rad)"
    else:
        header = "Frequency (Hz)" + "".join(
            f",{n}_mag (V),{n}_phase (deg)" for n in nodes
        )
    peak = 0.0
    samples = []
    with subprocess.Popen([*command, str(path)], stdout=subprocess.PIPE) as child:
        if child.stdout.readline().rstrip() != header.encode():
            raise SystemExit(f"Unexpected header from {command}")
        for i, line in enumerate(child.stdout):
            if i % 256 == 0:
                peak = max(peak, high_water(child.pid))
            values = line.split(b",")
            if len(values) != (3 if selected else 2 * len(nodes) + 1):
                raise SystemExit(f"Wrong number of columns at sample {i}")
            hz, v, phase = map(float, (values[0], *values[-2:]))
            if hz != i + 1 or not math.isfinite(v) or not math.isfinite(phase):
                raise SystemExit(f"Bad frequency or phasor at sample {i}")
            samples.append((v, phase if selected else math.radians(phase)))
        if child.wait() or len(samples) != points:
            raise SystemExit(f"AC run failed or incomplete for {command}")
    return samples, f"{peak:.2f}" if peak else "unavailable"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--workers", type=int, default=4)
    args = parser.parse_args()
    deck, nodes = ladder(128, False, 1)
    print("Points | Workers | Full CSV MiB | Selected MiB")
    with TemporaryDirectory() as directory:
        path = Path(directory) / "ladder.cir"
        for points in (512, 4096, 16384):
            path.write_bytes(
                deck.split(b".AC LIN")[0] + f".AC LIN {points} 1 {points}\n.END\n".encode()
            )
            options = (args.binary.resolve(), path, nodes, args.workers, points)
            full, full_peak = measure(*options, selected=False)
            probes, probe_peak = measure(*options, selected=True)
            for i, ((v, phase), (pv, pp)) in enumerate(zip(full, probes)):
                if v != pv or abs(phase - pp) > 1e-14:
                    raise SystemExit(f"Selected and full CSV disagree at {i + 1} Hz")
            print(f"{points} | {args.workers} | {full_peak} | {probe_peak}", flush=True)


if __name__ == "__main__":
    main()
