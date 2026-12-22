#!/usr/bin/env python3
"""Count threads created by fresh Linux SPICECraft processes, without timing.

Requires strace and permission to trace child processes. The candidate must
start exactly the explicit sweep workers and match the baseline CSV.
"""
import argparse
import os
from pathlib import Path
import re
import subprocess
import tempfile

import fet_ac


def load_bank(n):
    lines = ["* Threshold check", "V1 in 0 AC 1"]
    for i in range(n - 2):
        lines += [f"R{i} in x{i} 1k", f"C{i} x{i} 0 1n"]
    return ("\n".join(lines) + "\n.ac lin 17 0 1600\n.end\n").encode("ascii")


def trace(binary, deck, workers, global_size):
    with tempfile.TemporaryDirectory() as temp:
        logs = Path(temp)
        # A short sweep may finish and exit_group can kill a late worker
        # before its PR_SET_NAME. Give already spawned threads time to set
        # their names at process exit. This trace is never used for timing.
        cmd = ["strace", "-ff", "-qq", "-e", "trace=clone,clone3,prctl",
               "-e", "inject=exit_group:delay_enter=50ms",
               "-o", str(logs / "trace"), str(binary), "--strict", "--workers", str(workers), "-"]
        run = subprocess.run(cmd, input=deck, capture_output=True, timeout=90,
                             env={**os.environ, "RAYON_NUM_THREADS": str(global_size)})
        if run.returncode or run.stderr or not run.stdout.startswith(b"Frequency (Hz),"):
            raise ValueError(f"{binary} failed under strace  {run.stderr.decode(errors='replace')}")
        files = list(logs.glob("trace.*"))
        lines = [line for path in files for line in path.read_text().splitlines()]
        # Count successful thread starts only. For example, a clone3 call
        # returning ENOSYS and the subsequent working clone count as one.
        children = [line for line in lines if "CLONE_THREAD" in line
                    and re.fullmatch(r"clone3?\(.*\)\s+= [1-9][0-9]*", line)]
        if len(files) != len(children) + 1:
            raise ValueError(f"ambiguous trace, {len(files)} tasks and {len(children)} thread starts")
        names = [name for line in lines if
                 (name := re.search(r'prctl\(PR_SET_NAME, "spice-sweep-(\d+)"\)\s+= 0', line))]
        expected = 0 if workers == 1 else workers
        observed = sorted(int(m[1]) for m in names)
        if observed != list(range(expected)):
            raise ValueError(f"{binary} --workers {workers} started {len(children)} threads "
                             f"with private worker indices {observed}, expected {list(range(expected))}")
        return run.stdout, len(children), len(names)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--baseline", type=Path, required=True)
    parser.add_argument("--candidate", type=Path, required=True)
    args = parser.parse_args()
    cases = [("RC 99", load_bank(99)), ("RC 100", load_bank(100)),
             ("FET 262", fet_ac.make_deck(256))]
    results = []
    for name, deck in cases:
        reference = None
        for global_size in (2, 4):
            for workers in (1, 4):
                counts = []
                for binary in (args.baseline, args.candidate):
                    data, started, named = trace(binary.resolve(), deck, workers, global_size)
                    if reference is None:
                        reference = data
                    if data != reference:
                        raise ValueError(f"{binary} output differs on {name} with {workers} workers")
                    counts.append(started)
                if counts[1] != named:
                    raise ValueError(f"{name} started {counts[1]} threads for {named} private workers")
                results.append(f"| {name} | {global_size} | {workers} | {counts[0]} | {counts[1]} |")
    print("| Circuit | RAYON_NUM_THREADS | Workers | Baseline starts | Candidate starts |")
    print("| --- | ---: | ---: | ---: | ---: |")
    print(*results, sep="\n")


if __name__ == "__main__":
    main()
