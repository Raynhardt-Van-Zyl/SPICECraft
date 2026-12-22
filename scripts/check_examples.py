"""Run every bundled deck and compare strict and default CSV byte for byte."""

import argparse
import csv
import io
from itertools import zip_longest
from pathlib import Path
import subprocess


EXAMPLES = Path(__file__).resolve().parents[1] / "spice-core" / "examples"


def run(binary, path, options):
    command = [str(binary), *options, str(path)]
    result = subprocess.run(command, capture_output=True)
    label = " ".join([path.name, *options])
    if result.returncode != 0:
        reason = result.stderr.decode(errors="replace").strip()
        raise SystemExit(f"{label} exited with {result.returncode}\n{reason}")
    rows = csv.reader(io.StringIO(result.stdout.decode("utf-8")), strict=True)
    header = next(rows, None)
    if not header:
        raise SystemExit(f"{label} returned no header")
    count = 0
    for count, row in enumerate(rows, 1):
        if len(row) != len(header):
            raise SystemExit(f"{label} returned an incomplete record at row {count}")
    if not count:
        raise SystemExit(f"{label} returned no data")
    return result.stdout


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    binary = parser.parse_args().binary.resolve()
    decks = sorted(EXAMPLES.glob("*.cir"))
    if not decks:
        raise SystemExit(f"No example circuits found in {EXAMPLES}")
    for path in decks:
        default = run(binary, path, [])
        for workers in ("1", "4"):
            strict = run(binary, path, ["--strict", "--workers", workers])
            if strict != default:
                lines = zip_longest(default.splitlines(True), strict.splitlines(True))
                first = next(i for i, (a, b) in enumerate(lines, 1) if a != b)
                raise SystemExit(
                    f"{path.name} differed in strict mode with {workers} workers at line {first}"
                )
    print(f"Matched {len(decks)} decks in default and strict modes with 1 and 4 workers.")


if __name__ == "__main__":
    main()
