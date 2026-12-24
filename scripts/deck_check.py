#!/usr/bin/env python3
"""Run decks as users write them, random decks and damaged decks.

    deck_check.py --binary SPICECRAFT --damaged
    deck_check.py --binary SPICECRAFT --transient
    deck_check.py --binary SPICECRAFT --ngspice NGSPICE

The first form damages these decks and random circuits with fixed seeds. Each run must end
in time with a result or an error message. The second form compares the decks in
`decks/transient` with the references in `transient_references.py`. The third form compares
the decks, the references and random circuits with ngspice 44.2. See CONTRIBUTING.md.

A deck in `scripts/decks` ends with its limits:

    * CHECK name limit          largest relative difference from ngspice
    * KNOWN name least most #1  a known difference and its issue

A known difference outside its range is an error too, so that the note stays true.

A deck in `decks/transient` names one voltage and has one limit for each of its values:

    * PROBE V(out)              the voltage
    * CHECK steps 900           most steps. The run stops there
    * CHECK error 2e-4 from 5e-3
                                largest distance in volts between the reference and the
                                straight lines through the samples, here only after 5 ms
    * CHECK mean 0.01 of 2.502  largest difference from this mean voltage. In the same way
                                `crossing` is the first time at 2.5 V, and `period` the mean
                                time between two upward crossings of 0 V. With `period`, the
                                table must also have as many cycles as the reference,
                                unless a KNOWN note has its present value
    * KNOWN error 0.03 0.05 #1  the present value, which is beyond the limit, and its issue
    * STOPS error 10e-3 after 9e-6 #1
                                the run reaches its step limit today, but not before 9 us.
                                Until then the voltage stays within this distance of the
                                reference. `STOPS mean` compares the mean voltage of this part
    * FINE .tran 10u 2m 0 1u    with this card, ngspice must keep a tenth of each limit

When such a deck meets its limit, its KNOWN or STOPS note is a fault and must go.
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

from transient_references import REFERENCES, lines as straight_lines

DECKS = Path(__file__).resolve().parent / "decks"
TRANSIENT = DECKS / "transient"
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


def ngspice(program, circuit, commands, folder, limit=TIME_LIMIT):
    """Run commands on a circuit in a folder and return what ngspice prints."""
    deck = f"* deck check\n{circuit}\n{OPTIONS}\n.control\n{commands}\nquit\n.endc\n.end\n"
    path = Path(folder, "deck.cir")
    path.write_text(deck, encoding="utf-8")
    _, output, errors = run([program, "-n", "-b", str(path)], folder=folder, limit=limit)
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


def trace_notes(deck):
    """Return the notes of a transient deck, or raise ValueError."""
    texts = {kind: re.findall(rf"^\* {kind} (.*)$", deck, re.MULTILINE)
             for kind in ("PROBE", "CHECK", "KNOWN", "STOPS", "FINE")}
    limits, known = {}, {}
    for text in texts["CHECK"]:
        words = text.split()
        if words[0] in limits or not re.fullmatch(
                r"steps [1-9]\d*|error \S+( from \S+)?|(mean|crossing|period) \S+ of \S+", text):
            raise ValueError(f"wrong note CHECK {text}")
        limits[words[0]] = float(words[1]), float(words[3]) if len(words) > 2 else 0.0
    for text in texts["KNOWN"]:
        name, least, most, issue = re.fullmatch(r"(\w+) (\S+) (\S+) (#\d+)", text).groups()
        if name in known or not limits[name][0] < float(least) < float(most):
            raise ValueError(f"wrong note KNOWN {text}")
        known[name] = float(least), float(most), issue
    stops = [re.fullmatch(r"(error|mean) (\S+) after (\S+) (#\d+)", text).groups()
             for text in texts["STOPS"]]
    if "steps" not in limits or len(limits) < 2:
        raise ValueError("needs CHECK steps and one more CHECK")
    if len(texts["PROBE"]) != 1 or len(texts["FINE"]) != 1 or len(stops) > 1 or stops and known:
        raise ValueError("needs one PROBE, one FINE and either KNOWN or one STOPS")
    fine = texts["FINE"][0]
    stop, unit = re.fullmatch(r"\.tran \S+ ([\d.]+)([mun]?) 0 .+", fine).groups()
    end = float(stop) * {"": 1, "m": 1e-3, "u": 1e-6, "n": 1e-9}[unit]
    stops = [(name, float(limit), float(least), issue) for name, limit, least, issue in stops]
    if not all(0 < least < end for _, _, least, _ in stops):
        raise ValueError(f"wrong note STOPS {texts['STOPS'][0]}")
    return texts["PROBE"][0], limits, known, stops, (fine, end)


def crossings(times, values, level):
    """Return the times at which the straight lines pass a level, and if they rise there."""
    return [(t1 + (level - v1) * (t2 - t1) / (v2 - v1), v2 > v1)
            for t1, t2, v1, v2 in zip(times, times[1:], values, values[1:])
            if min(v1, v2) < level <= max(v1, v2)]


def mean_value(times, values):
    """Return the mean of the straight lines through the samples."""
    area = sum((t2 - t1) * (v1 + v2) / 2 for t1, t2, v1, v2 in
               zip(times, times[1:], values, values[1:]))
    return area / (times[-1] - times[0])


def rising(times, values, level):
    return [time for time, rises in crossings(times, values, level) if rises]


def check_cycles(times, values, reference, points, period):
    """Raise RuntimeError unless the table swings as often as the reference.

    Each cycle must pass 0 V and reach half of the largest reference voltage on both sides.
    One cycle more or less is allowed, because the run can end beside a crossing. The first
    cycle must begin within a quarter of a period of the reference."""
    points = [time for time in points if time <= times[-1]]
    expected = [reference(time) for time in points]
    half = max(expected) / 2
    for level in (-half, 0, half):
        count, right = (len(rising(*table, level)) for table in ((times, values), (points, expected)))
        if abs(count - right) > 1:
            raise RuntimeError(f"the voltage rises {count} times through {level:.3g} V, "
                               f"the reference {right} times")
    first, right = (rising(*table, 0)[:1] for table in ((times, values), (points, expected)))
    if first and right and abs(first[0] - right[0]) > period / 4:
        raise RuntimeError(f"the first cycle begins at {first[0]:.3g} s, not at {right[0]:.3g} s")


def trace_values(times, values, limits, reference, points, known=()):
    """Return the distance of each checked value from its reference.

    A known difference of the period moves the cycles, so only its range is checked."""
    result = {}
    if "steps" in limits:
        result["steps"] = len(times) - 1
    if "error" in limits:
        line, begin = straight_lines(list(zip(times, values))), limits["error"][1]
        # Between two of these times the straight line has no bend, so only a bend of the
        # reference can hide a larger distance. A unit test holds this below 1/20 of the limit.
        result["error"] = max(abs(line(time) - reference(time)) for time in (*times, *points)
                              if begin <= time <= times[-1])
    if "mean" in limits:
        result["mean"] = abs(mean_value(times, values) - limits["mean"][1])
    if "crossing" in limits:
        first = min((time for time, _ in crossings(times, values, 2.5)), default=math.inf)
        result["crossing"] = abs(first - limits["crossing"][1])
    if "period" in limits:
        if "period" not in known:
            check_cycles(times, values, reference, points, limits["period"][1])
        starts = rising(times, values, 0)
        mean = (starts[-1] - starts[0]) / (len(starts) - 1) if len(starts) > 1 else math.inf
        result["period"] = abs(mean - limits["period"][1])
    return result


def trace(rows):
    """Return the times and the values of a table, or raise RuntimeError."""
    try:
        times, values = zip(*((float(time), float(value)) for time, value in rows))
    except ValueError:
        raise RuntimeError("the table is empty or not complete") from None
    if not all(map(math.isfinite, times + values)):
        raise RuntimeError("a value is not a finite number")
    if not all(a < b for a, b in zip(times, times[1:])):
        raise RuntimeError("the times do not increase")
    return times, values


def run_trace(binary, deck, probe, steps):
    """Run a transient deck in SPICECraft.

    Return the times, the values and the time at which the step limit stopped the run. This
    is None after a complete run. Any other error raises RuntimeError."""
    code, output, errors = run([binary, "--strict", "--tran-probe", probe,
                                "--tran-max-steps", str(steps), "-"], deck)
    stop = re.search(rf"transient reached the {steps} step limit at t=(\S+) s before", errors)
    if code != 0 and not (code == 1 and stop):
        raise RuntimeError(f"SPICECraft: exit code {code}, {errors.strip()[:300]}")
    times, values = trace(line.split(",") for line in output.splitlines()[1:])
    if times[0] != 0:
        raise RuntimeError(f"the table starts at {times[0]} s, not at 0 s")
    if code == 0:
        return times, values, None
    if len(times) - 1 != steps:
        raise RuntimeError(f"the table has {len(times) - 1} steps, but the run stopped after {steps}")
    return times, values, float(stop[1])


def compare_trace(path, binary, program=None):
    """Compare one deck with its reference. Return the report and the faults.

    With `program`, ngspice runs the deck with its FINE card to confirm the reference."""
    deck = path.read_text(encoding="utf-8")
    name = path.stem + (" ngspice" if program else "")
    try:
        probe, limits, known, stops, (fine, end) = trace_notes(deck)
        reference, points = REFERENCES[path.stem]()
    except (AttributeError, KeyError, ValueError) as error:
        return [], [f"{name}: a wrong note or no reference: {error!r}"]
    try:
        if program:
            circuit = "\n".join(fine if line.lower().startswith(".tran") else line
                                for line in deck.splitlines()[1:]
                                if not line.startswith("*") and line.lower() != ".end")
            with tempfile.TemporaryDirectory() as folder:
                output, errors = ngspice(program, circuit, "\n".join([
                    "set wr_singlescale", "set numdgt=12", "run", f"wrdata trace.dat {probe}",
                ]), folder)
                try:
                    rows = Path(folder, "trace.dat").read_text().splitlines()
                except OSError:
                    raise RuntimeError((output + errors)[-600:]) from None
            times, values = trace(line.split() for line in rows)
            limits = {key: (limit / 10, value) for key, (limit, value) in limits.items()
                      if key != "steps"}
            known = {}
        else:
            steps = int(limits["steps"][0])
            times, values, stopped = run_trace(binary, deck, probe, steps)
            end = points[-1] if stopped is None else stopped
            if stops and stopped is None:
                raise RuntimeError("the run ends now. Remove its STOPS note")
            if stopped is not None and not stops:
                raise RuntimeError(f"the run reaches its limit of {steps} steps at {stopped} s")
        if not math.isclose(times[-1], end, rel_tol=1e-9):
            raise RuntimeError(f"the table ends at {times[-1]} s, not at {end} s")
        if stops and not program:
            # The limits of the deck are for the whole run. Compare the part that exists.
            key, limit, least, issue = stops[0]
            if end < least:
                raise RuntimeError(f"the run stops at {end} s, before {least} s")
            part = [time for time in points if time < end] + [end]
            goal = mean_value(part, [reference(time) for time in part]) if key == "mean" else 0.0
            limits, known = {key: (limit, goal)}, {key: (0.0, limit, issue)}
            name += f" stops after {steps} steps at {end:.3g} s,"
        found = trace_values(times, values, limits, reference, points, known)
    except RuntimeError as error:
        return [], [f"{name}: {error}"]
    lines, faults = [], []
    for key, value in found.items():
        least, most, issue = known.get(key, (0.0, limits[key][0], None))
        lines.append(f"{name} {key}: {value:.3g} of {limits[key][0]:g}"
                     + (f", known fault {issue}" if issue else ""))
        if not least <= value <= most:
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


def check_decks(compare, folder, binary, program, pool):
    """Compare each deck of a folder and print the report."""
    paths = sorted(folder.glob("*.cir"))
    faults = [] if paths else [f"no decks in {folder}"]
    for lines, wrong in pool.map(lambda path: compare(path, binary, program), paths):
        if lines:
            print(*lines, sep="\n")
        faults += wrong
    return faults


def check_values(binary, program, seeds, pool):
    """Compare the decks, the references and the random circuits with ngspice."""
    faults = check_decks(compare_deck, DECKS, binary, program, pool)
    faults += check_decks(compare_trace, TRANSIENT, binary, program, pool)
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
    parser.add_argument("--transient", action="store_true",
                        help="compare transient decks with their references")
    parser.add_argument("--seeds", type=int, default=300,
                        help="number of random circuits for ngspice")
    options = parser.parse_args()
    if not (options.damaged or options.transient or options.ngspice):
        parser.error("choose --damaged, --transient or --ngspice")
    program = options.ngspice and shutil.which(options.ngspice)
    if options.ngspice and not program:
        parser.error(f"cannot run {options.ngspice}")
    faults = []
    with concurrent.futures.ThreadPoolExecutor(os.cpu_count()) as pool:
        if options.damaged:
            faults += check_damaged(options.binary, pool)
        if options.transient:
            faults += check_decks(compare_trace, TRANSIENT, options.binary, None, pool)
        if program:
            program = str(Path(program).resolve())
            faults += check_values(options.binary, program, options.seeds, pool)
    for fault in faults:
        print(f"FAULT {fault}", file=sys.stderr)
    return 1 if faults else 0


if __name__ == "__main__":
    sys.exit(main())
