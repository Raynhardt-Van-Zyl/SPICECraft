#!/usr/bin/env python3
"""Run decks as users write them, random decks and damaged decks.

    deck_check.py --binary SPICECRAFT --damaged
    deck_check.py --binary SPICECRAFT --ngspice NGSPICE

The first form damages these decks and random circuits with fixed seeds. Each run must end
in time with a result or an error message. The second form compares the decks and random
circuits with ngspice 44.2. See CONTRIBUTING.md.

A deck in `scripts/decks` ends with its limits:

    * CHECK name limit          largest relative difference from ngspice
    * KNOWN name least most #1  a known difference and its issue

A known difference outside its range is an error too, so that the note stays true.
"""

import argparse
import cmath
import collections
import concurrent.futures
import math
import os
import random
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

DECKS = Path(__file__).resolve().parent / "decks"
# In seconds. ngspice never ends for a random circuit without a bias.
TIME_LIMIT = 180
RANDOM_LIMIT = 20
RESULTS = ("agrees", "second bias", "no reference")
DAMAGE = ["\0", "\ufeff", "(", ")", "{", "}", "'", '"', "=", "+", "-", "^", ",", "\n+", "\r", "\t",
          "1e999", "-1e999", "nan", "inf", "1e-400", "µ", "GND", ".ends", ".subckt x a\n",
          ".param a={a}\n", ".step", "{" * 80, "9" * 400, "*"]
OPTIONS = ".options reltol=1e-5 abstol=1e-14 vntol=1e-8 chgtol=1e-16"


def run(command, text=None, folder=None, limit=TIME_LIMIT):
    """Return the exit code and both outputs. The code is None after a time-out."""
    try:
        done = subprocess.run(
            command, input=text, capture_output=True, text=True, timeout=limit,
            encoding="utf-8", errors="replace", cwd=folder,
        )
    except subprocess.TimeoutExpired:
        return None, "", f"no result after {limit} s"
    return done.returncode, done.stdout, done.stderr


def spicecraft(binary, deck):
    code, output, errors = run([binary, "-"], deck)
    if code != 0:
        raise RuntimeError(f"SPICECraft: {errors.strip()[:300]}")
    rows = [line.split(",") for line in output.splitlines()]
    if len(rows) < 2:
        raise RuntimeError("SPICECraft gave no result")
    return rows


def ngspice(program, circuit, commands, folder, limit=TIME_LIMIT, options=OPTIONS, flags=()):
    """Run commands on a circuit in a folder and return what ngspice prints."""
    deck = f"* deck check\n{circuit}\n{options}\n.control\n{commands}\nquit\n.endc\n.end\n"
    path = Path(folder, "deck.cir")
    path.write_text(deck, encoding="utf-8")
    _, output, errors = run([program, *flags, "-n", "-b", str(path)], folder=folder, limit=limit)
    return output, errors


def measure(program, circuit, commands):
    """Return the measured values by name, and the end of the log."""
    with tempfile.TemporaryDirectory() as folder:
        output, errors = ngspice(program, circuit, commands, folder)
    values = {}
    for name, value in re.findall(r"^\s*(\w+)\s*=\s*(\S+)", output, re.MULTILINE):
        try:
            values[name.lower()] = float(value)
        except ValueError:
            pass
    return values, (output + errors)[-600:]


def compare_deck(path, binary, program):
    """Compare each measurement of one deck. Return the report and the faults."""
    deck = path.read_text(encoding="utf-8")
    title, _, body = deck.partition("\n")
    checks = {name.lower(): float(limit) for name, limit in
              re.findall(r"^\* CHECK (\S+) (\S+)$", deck, re.MULTILINE)}
    known = {name.lower(): (float(least), float(most), issue) for name, least, most, issue in
             re.findall(r"^\* KNOWN (\S+) (\S+) (\S+) (#\d+)$", deck, re.MULTILINE)}
    cards = [line for line in body.splitlines() if not line.startswith("*")]
    measures = [line[1:] for line in cards if line.lower().startswith(".meas")]
    circuit = [line for line in cards if not line.lower().startswith((".meas", ".end"))]
    names = {line.split()[2].lower() for line in measures}
    lines, faults = [], []
    if names != set(checks) | set(known) or set(checks) & set(known):
        return lines, [f"{path.name}: each .meas needs one CHECK or KNOWN line"]
    try:
        rows = spicecraft(binary, deck)
    except RuntimeError as error:
        return lines, [f"{path.name}: {error}"]
    ours = {name.lower(): float(value) for name, value in rows[1:]}
    theirs, log = measure(program, "\n".join(circuit), "\n".join(["run", *measures]))
    if not names <= set(ours):
        return lines, [f"{path.name}: SPICECraft gave no value for {names - set(ours)}"]
    if not names <= set(theirs):
        return lines, [f"{path.name}: ngspice gave no value for {names - set(theirs)}\n{log}"]
    for name in sorted(names):
        difference = abs(ours[name] - theirs[name]) / max(abs(theirs[name]), 1e-300)
        text = f"{path.stem} {name}: {ours[name]:.6g}, ngspice {theirs[name]:.6g}"
        if name in checks:
            least, most, note = 0.0, checks[name], ""
        else:
            least, most, issue = known[name]
            note = f", known difference {issue}"
        lines.append(f"{text}, difference {difference:.2g} of {most:g}{note}")
        if not least <= difference <= most:
            faults.append(f"{lines[-1]} (allowed {least:g} to {most:g})")
    return lines, faults


# The transistors have no GAMMA. With a forward biased bulk, the small signals of ngspice
# do not match the slope of its own bias.
MODELS = """\
.model D1 D(IS=1e-14 N=1 RS=2 CJO=2p VJ=0.7 M=0.4 TT=3n)
.model D2 D(IS=1e-9 N=1.5 BV=6 IBV=1m CJO=10p)
.model QN NPN(IS=1e-15 BF=120 BR=3 VAF=60 VAR=15 CJE=2p CJC=1p TF=0.3n TR=5n IKF=20m ISE=1e-13 NE=1.8)
.model QP PNP(IS=3e-15 BF=50 BR=2 VAF=30 CJE=2p CJC=1p TF=1n)
.model MN NMOS(LEVEL=1 VTO=0.8 KP=80u LAMBDA=0.03 IS=1e-14 CGSO=0.2n CGDO=0.2n)
.model MP PMOS(LEVEL=1 VTO=-0.9 KP=30u LAMBDA=0.04 IS=1e-14 CGSO=0.2n CGDO=0.2n)
"""


def random_circuit(seed):
    """Return the nodes and the cards of a random circuit.

    No device connects to both ground and the supply, and each bulk is at its usual rail.
    Otherwise an ideal source could force volts across a junction. Its conductance would
    then hide all others, and SPICECraft refuses the small signals of such a circuit."""
    pick = random.Random(seed)
    nodes = [f"n{i}" for i in range(1, pick.randint(4, 7) + 1)]
    bias = pick.uniform(-1, 3)
    supply = pick.choice([5, 12, 3.3, -5, 15])
    low, high = ("0", "n1") if supply > 0 else ("n1", "0")
    cards = [
        f"V1 n1 0 {supply}",
        f"VI in 0 DC {bias:.3g} AC 1 SIN({bias:.3g} {pick.uniform(0.1, 1.5):.3g} 100k)",
        f"Rin in {pick.choice(nodes[1:])} {pick.choice([100, 1000, 10000])}",
    ]

    def value(least, most):
        return f"{10 ** pick.uniform(least, most):.3g}"

    def pins(count):
        return " ".join(pick.sample([*nodes, "0"], count))

    def device_pins(count):
        while {"0", "n1"} <= set((chosen := pins(count)).split()):
            pass
        return chosen

    for i, node in enumerate(nodes[1:]):
        cards.append(f"RG{i} {node} {pick.choice(['0', 'n1'])} {value(3, 5.5)}")
    for i in range(1, pick.randint(3, 8) + 1):
        kind = pick.choice("RRDDZQPMNCCLEG")
        if kind == "R":
            cards.append(f"R{i} {pins(2)} {value(2, 5)}")
        elif kind in "DZ":
            cards.append(f"D{i} {device_pins(2)} {'D1' if kind == 'D' else 'D2'}")
        elif kind in "QP":
            cards.append(f"Q{i} {device_pins(3)} {'QN' if kind == 'Q' else 'QP'}")
        elif kind in "MN":
            bulk = f"{low} MN" if kind == "M" else f"{high} MP"
            cards.append(f"M{i} {device_pins(3)} {bulk} W={pick.randint(2, 50)}u L=1u")
        elif kind == "C":
            cards.append(f"C{i} {pins(2)} {value(-11, -8)}")
        elif kind == "L":
            first, second = pins(2).split()
            cards.append(f"RL{i} {first} l{i} {value(1, 3)}")
            cards.append(f"L{i} l{i} {second} {value(-5, -3)}")
        elif kind == "E":
            cards.append(f"E{i} e{i} 0 {pins(2)} {pick.uniform(-5, 5):.3g}")
            cards.append(f"RE{i} e{i} {pick.choice(nodes[1:])} {value(2, 4)}")
        else:
            first, *control = pins(3).split()
            gain = pick.uniform(-1e-3, 1e-3)
            cards.append(f"G{i} {first} 0 {' '.join(control)} {gain:.3g}")
    return nodes, "\n".join(cards) + "\n" + MODELS


def random_tables(program, circuit, names):
    """Return the bias and the small signals that ngspice computes, or `None`."""
    parts = [f"{part}(v({name}))" for name in names for part in ("real", "imag")]
    with tempfile.TemporaryDirectory() as folder:
        ngspice(program, circuit, "\n".join([
            "set wr_singlescale", "set numdgt=12",
            "op", "wrdata op.dat " + " ".join(f"v({name})" for name in names),
            "ac dec 2 100 1g", "wrdata ac.dat " + " ".join(parts),
        ]), folder, RANDOM_LIMIT)
        try:
            bias, signals = ([[float(value) for value in line.split()] for line in
                              Path(folder, file).read_text().splitlines()]
                             for file in ("op.dat", "ac.dat"))
        except (OSError, ValueError):
            return None
    # ngspice can stop at its time limit in the middle of a table.
    if not bias or len(bias[0]) != len(names) + 1 or not signals:
        return None
    if any(len(row) != len(parts) + 1 for row in signals):
        return None
    return dict(zip(names, bias[0][1:])), signals


def compare_random(seed, binary, program):
    """Compare the bias and the small signals of one random circuit.

    Return "agrees", "second bias", "no reference" or a description of the difference."""
    nodes, circuit = random_circuit(seed)
    names = nodes[1:]
    error = None
    try:
        bias = spicecraft(binary, f"* random {seed}\n{circuit}.op\n.end\n")
        signals = spicecraft(binary, f"* random {seed}\n{circuit}.ac dec 2 100 1g\n.end\n")
    except RuntimeError as failure:
        error = str(failure)
        # Neither program finds a bias for some circuits, but a crash is a fault.
        if "Convergence failed" not in error:
            return error
    reference = random_tables(program, circuit, names)
    if reference is None:
        return "no reference"
    if error:
        return error
    ours = dict(zip(bias[0], map(float, bias[1])))

    def differs():
        return [name for name in names
                if not abs(ours[name] - reference[0][name]) <= 1e-4 * max(1.0, abs(ours[name]))]

    result = "agrees"
    if differs():
        # A circuit with feedback can have several biases. ngspice must keep ours.
        start = ".nodeset " + " ".join(f"v({name})={ours[name]!r}" for name in names)
        reference = random_tables(program, f"{circuit}{start}", names) or reference
        if name := "".join(differs()[:1]):
            return f"V({name}) is {ours[name]:.6g}, ngspice {reference[0][name]:.6g}"
        result = "second bias"
    if len(signals) - 1 != len(reference[1]):
        return f"{len(signals) - 1} frequencies, ngspice {len(reference[1])}"
    for row, line in zip(signals[1:], reference[1]):
        ours = dict(zip(signals[0], map(float, row)))
        if not math.isclose(float(row[0]), line[0], rel_tol=1e-9):
            return f"frequency {row[0]}, ngspice {line[0]}"
        # Both programs add small conductances to a junction. Far below the
        # signal of 1 V only rounding is left.
        largest = max(map(abs, line[1:]))
        for i, name in enumerate(names):
            value = cmath.rect(ours[f"{name}_mag (V)"], math.radians(ours[f"{name}_phase (deg)"]))
            expected = complex(*line[1 + 2 * i:3 + 2 * i])
            if not abs(value - expected) <= 1e-3 * abs(expected) + 1e-6 * largest + 1e-12:
                return f"V({name}) at {row[0]} Hz is {value:.6g}, ngspice {expected:.6g}"
    return result


def damage(deck, seed):
    """Change a deck in a few places, as an editor or a bad copy could."""
    pick = random.Random(seed)
    characters = list(deck)
    for _ in range(pick.randint(1, 3)):
        start = pick.randrange(len(characters) + 1)
        end = min(len(characters), start + pick.choice([1, 1, 2, 5, 40]))
        kind = pick.randrange(5)
        if kind == 0:
            del characters[start:end]
        elif kind == 1:
            characters[start:start] = pick.choice(DAMAGE)
        elif kind == 2:
            characters[start:start] = characters[start:end] * pick.randint(1, 50)
        elif kind == 3:
            characters[start:end] = reversed(characters[start:end])
        else:
            lines = "".join(characters).split("\n")
            pick.shuffle(lines)
            characters = list("\n".join(lines))
    return "".join(characters)


def check_damaged(binary, pool):
    """Every damaged deck must end with a result or with an error message."""
    decks = [(path.stem, path.read_text(encoding="utf-8")) for path in sorted(DECKS.glob("*.cir"))]
    decks += [(f"random {seed}", random_circuit(seed)[1] + ".op\n.end\n")
              for seed in range(1, 11)]
    jobs = [(name, damage(deck, seed), seed, mode) for name, deck in decks
            for seed in range(1, 26) for mode in ([], ["--strict"])]

    def attempt(job):
        _, deck, _, mode = job
        steps = ["--tran-max-steps", "300"] if ".tran" in deck.lower() else []
        return run([binary, *mode, *steps, "-"], deck)

    faults, finished = [], 0
    for (name, _, seed, mode), (code, output, errors) in zip(jobs, pool.map(attempt, jobs)):
        finished += code == 0
        values = output.lower().partition("\n")[2]
        empty = not (errors if code else values).strip()
        if code not in (0, 1, 2) or empty or not code and re.search(r"\b(nan|inf)\b", values):
            faults.append(f"{name}, damage seed {seed} {mode}: exit code {code}, "
                          f"{errors.strip()[-300:]}")
    print(f"{len(jobs)} runs of damaged decks, {finished} with a result")
    return faults


def check_values(binary, program, seeds, pool):
    """Compare the decks and the random circuits with ngspice."""
    faults = []
    for lines, wrong in pool.map(lambda path: compare_deck(path, binary, program),
                                 sorted(DECKS.glob("*.cir"))):
        print(*lines, sep="\n")
        faults += wrong
    results = dict(zip(range(1, seeds + 1), pool.map(
        lambda seed: compare_random(seed, binary, program), range(1, seeds + 1))))
    count = collections.Counter(results.values())
    faults += [f"random {seed}: {result}" for seed, result in results.items() if result not in RESULTS]
    if count["no reference"] > seeds // 20:
        faults.append("ngspice finds no bias for too many random circuits")
    print(f"{seeds} random circuits:", ", ".join(f"{count[name]} {name}" for name in RESULTS))
    return faults


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--binary", required=True, help="the spicecraft program")
    parser.add_argument("--ngspice", help="the ngspice 44.2 program")
    parser.add_argument("--damaged", action="store_true", help="run damaged decks")
    parser.add_argument("--seeds", type=int, default=300,
                        help="number of random circuits for ngspice")
    options = parser.parse_args()
    if not options.damaged and not options.ngspice:
        parser.error("choose --damaged or --ngspice")
    program = options.ngspice and shutil.which(options.ngspice)
    if options.ngspice and not program:
        parser.error(f"cannot run {options.ngspice}")
    faults = []
    with concurrent.futures.ThreadPoolExecutor(os.cpu_count()) as pool:
        if options.damaged:
            faults += check_damaged(options.binary, pool)
        if program:
            program = str(Path(program).resolve())
            faults += check_values(options.binary, program, options.seeds, pool)
    for fault in faults:
        print(f"FAULT {fault}", file=sys.stderr)
    return 1 if faults else 0


if __name__ == "__main__":
    sys.exit(main())
