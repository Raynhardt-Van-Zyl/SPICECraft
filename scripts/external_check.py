#!/usr/bin/env python3
"""Run the circuits of other people and count what works. See EXTERNAL.md.

    external_check.py --binary SPICECRAFT                     compare with the recorded values
    external_check.py --binary SPICECRAFT --ngspice NGSPICE   check the recorded values too
    external_check.py --ngspice NGSPICE --record              record new ngspice values
    external_check.py --binary SPICECRAFT --record            record new states of SPICECraft

`scripts/external/decks.json` lists the decks with source, license, hash, analyses and
measurements. `recorded.json` holds the ngspice values and the state of each deck. The check
fails if a file has changed or if a deck does worse than recorded. It never downloads anything.

A deck file is data of a stranger. ngspice runs the commands of `.control` blocks and of lines
that start with `*#`, and it opens files. So ngspice never sees the file, only the prepared
text that `prepare` makes from it.
"""

import argparse
import bisect
import cmath
import collections
import concurrent.futures
import hashlib
import json
import math
import re
import shutil
import sys
import tempfile
from pathlib import Path

import deck_check

FOLDER = Path(__file__).resolve().parent / "external"
MODES = {"default": [], "strict": ["--strict"]}
# From bad to good. A wrong result without an error is worse than any error.
STATES = ("differs", "fails", "refused", "agrees")
ELECTRICAL = {".model", ".subckt", ".ends", ".param", ".func", ".global", ".ic", ".nodeset", ".temp"}
DROPPED = {".title", ".op", ".dc", ".ac", ".tran", ".noise", ".tf", ".step", ".meas", ".measure",
           ".print", ".plot", ".save", ".probe", ".width", ".options", ".option", ".opt",
           ".backanno"}
INCLUDES = {".include", ".inc", ".lib"}
# Errors that come after the import. Every other error says that a part of the deck is refused.
RUN_ERROR = re.compile(r"^Solver error|step limit|Singular matrix|Convergence failed|no finite result")
SCALE = {"t": 1e12, "g": 1e9, "meg": 1e6, "k": 1e3, "m": 1e-3, "u": 1e-6, "n": 1e-9, "p": 1e-12}

# The limits, fixed before the first run of SPICECraft on these decks. EXTERNAL.md has the reasons.
BIAS = (1e-3, 1e-4)        # of the value, plus volts
GAIN = (5e-3, 1e-6)        # of the value, plus a part of the largest gain of the signal
PHASE = 0.3                # degrees
LEVEL = 1e-2               # of the largest voltage of the signal in the run
SWING = 2e-2               # of the peak-to-peak value
EVENT = 1e-2               # of the time from the start of the window to the event
FREQUENCY = 5e-3           # of the frequency


class Refused(Exception):
    """The deck contains something that must not reach ngspice."""


def number(text):
    """Read a SPICE number such as `10n` or `5meg`."""
    value, suffix = re.fullmatch(r"([-+]?[\d.]+(?:e[-+]?\d+)?)([a-z]*)", text.lower()).groups()
    scale = "meg" if suffix.startswith("meg") else suffix[:1]
    return float(value) * SCALE.get(scale, 1.0)


def prepare(folder, name, files, title=True):
    """Return the circuit of a deck without commands, comments, analyses, options and output.

    Removed lines become `*`, so that the line numbers stay. Included text of the same deck
    folder goes to the end. Everything that is not known to be safe raises `Refused`."""
    folder = Path(folder).resolve()
    lines, included = [], []
    control = keep = False
    for index, line in enumerate((folder / name).read_text(encoding="utf-8-sig").splitlines()):
        card = line.strip()
        word = card.split()[0].lower() if card else ""
        if control or word == ".control":
            control = word != ".endc"
            lines.append("*")
            continue
        if word == ".end":
            break
        if index == 0 and title or not card or card.startswith("*"):
            lines.append("*")
            continue
        if card.startswith("+"):
            lines.append(line if keep else "*")
        else:
            keep = not word.startswith(".") or word in ELECTRICAL
            lines.append(line if keep else "*")
            if word in INCLUDES:
                target = card[len(word):].strip().strip("\"'")
                path = (folder / target).resolve()
                if folder not in path.parents or target not in files:
                    raise Refused(f"{name}:{index + 1}: file outside the deck: {target}")
                included += prepare(folder, target, files, title=False)
            elif not keep and word not in DROPPED:
                raise Refused(f"{name}:{index + 1}: unknown card {word}")
        # Code models and waveform files of ngspice can open any file.
        if keep and (word.startswith("a") or re.search(r"file\s*=", line, re.IGNORECASE)):
            raise Refused(f"{name}:{index + 1}: card that can open a file")
    if control:
        raise Refused(f"{name}: .control without .endc")
    return lines + included


def analysis_of(card):
    return card.split()[0].lower().lstrip(".")


def measure(kind, table, text):
    """Return the value of one measurement and the difference that is allowed from it.

    The table maps the axis `x` and each signal to a list. The measurements are described in
    EXTERNAL.md."""
    name, signal, *rest = text.split()
    axis, values = table["x"], table[signal.lower()]

    def at(x):
        if not axis[0] <= x <= axis[-1]:
            if math.isclose(x, axis[-1], rel_tol=1e-6) or math.isclose(x, axis[0], rel_tol=1e-6):
                return values[-1 if x > axis[0] else 0]
            raise ValueError(f"no value at {x:g}")
        right = min(max(bisect.bisect_left(axis, x), 1), len(axis) - 1)
        left = right - 1
        width = axis[right] - axis[left]
        share = (x - axis[left]) / width if width else 1.0
        return values[left] + share * (values[right] - values[left])

    if name in ("gain", "phase"):
        value = at(number(rest[0]))
        if name == "phase":
            return math.degrees(cmath.phase(value)), PHASE
        return abs(value), GAIN[0] * abs(value) + GAIN[1] * max(map(abs, values))
    if name == "value" and kind in ("op", "dc"):
        value = at(number(rest[0])) if rest else values[0]
        return value, BIAS[0] * abs(value) + BIAS[1]
    level_limit = LEVEL * max(map(abs, values))
    if name == "value":
        return at(number(rest[0])), level_limit

    def crossings(level, direction, start, stop):
        for left in range(len(axis) - 1):
            a, b = values[left] - level, values[left + 1] - level
            if a < 0 <= b and direction == "rise" or a > 0 >= b and direction == "fall":
                time = axis[left] + (axis[left + 1] - axis[left]) * a / (a - b)
                if start <= time <= stop:
                    yield time

    if name == "event":
        level, direction, count, start = rest
        start = number(start)
        found = list(crossings(number(level), direction, start, math.inf))
        if len(found) < int(count):
            raise ValueError(f"no event {text}")
        time = found[int(count) - 1]
        return time, EVENT * (time - start)
    if name == "frequency":
        level, start, stop = map(number, rest)
        found = list(crossings(level, "rise", start, stop))
        if len(found) < 2:
            raise ValueError(f"no oscillation {text}")
        value = (len(found) - 1) / (found[-1] - found[0])
        return value, FREQUENCY * value

    start, stop = map(number, rest)
    points = [(start, at(start)), *((x, y) for x, y in zip(axis, values) if start < x < stop),
              (stop, at(stop))]
    window = [y for _, y in points]
    if name == "max":
        return max(window), level_limit
    if name == "min":
        return min(window), level_limit
    if name == "swing":
        value = max(window) - min(window)
        return value, SWING * value
    pairs = list(zip(points, points[1:]))
    if name == "mean":
        area = sum((b[0] - a[0]) * (a[1] + b[1]) / 2 for a, b in pairs)
        return area / (stop - start), level_limit
    if name == "rms":
        area = sum((b[0] - a[0]) * (a[1] ** 2 + a[1] * b[1] + b[1] ** 2) / 3 for a, b in pairs)
        return math.sqrt(area / (stop - start)), level_limit
    raise ValueError(f"unknown measurement {text}")


def signals_of(analysis):
    return list(dict.fromkeys(text.split()[1].lower() for text in analysis["measure"]))


def nodes_of(signal):
    return re.fullmatch(r"v\(([^,()]+)(?:,([^,()]+))?\)", signal).groups()


def reference_table(program, circuit, analysis, fine, flags=()):
    """Run ngspice with fine or with its own default settings."""
    kind, signals = analysis_of(analysis["card"]), signals_of(analysis)
    command = analysis["card"].lstrip(".")
    if kind == "tran" and fine:
        words = command.split()
        stop = words[2]
        uic = " uic" if words[-1].lower() == "uic" else ""
        command = f"tran {analysis['step']} {stop} 0 {analysis['step']}{uic}"
    # LTspice allows a print step of zero, ngspice does not in any mode.
    command = re.sub(r"^tran 0 (\S+ \S+) (\S+)", r"tran \2 \1 \2", command)
    parts = [f"{part}({signal})" for signal in signals for part in ("real", "imag")] \
        if kind == "ac" else signals
    with tempfile.TemporaryDirectory() as folder:
        output, errors = deck_check.ngspice(program, circuit, "\n".join([
            "set wr_singlescale", "set numdgt=12", command, "wrdata table.dat " + " ".join(parts),
        ]), folder, options=deck_check.OPTIONS if fine else "", flags=flags)
        try:
            rows = [[float(value) for value in line.split()] for line in
                    Path(folder, "table.dat").read_text().splitlines()]
        except (OSError, ValueError):
            rows = []
    if not rows or any(len(row) != len(parts) + 1 for row in rows):
        raise RuntimeError(f"ngspice: no result for {analysis['card']}: {(output + errors)[-400:]}")
    columns = list(zip(*rows))
    table = {"x": columns[0]}
    for index, signal in enumerate(signals):
        table[signal] = [complex(*pair) for pair in zip(*columns[1 + 2 * index:3 + 2 * index])] \
            if kind == "ac" else columns[1 + index]
    return table


def spicecraft_table(binary, mode, circuit, analysis):
    """Run SPICECraft with its default settings. Return the table and the messages."""
    kind, signals = analysis_of(analysis["card"]), signals_of(analysis)
    options = list(MODES[mode])
    if kind == "tran":
        # Some decks ask for more steps than the default limit.
        options += ["--tran-max-steps", "10000000"]
        options += [word for signal in signals for word in ("--tran-probe", signal.upper())]
    elif kind == "ac":
        options += [word for signal in signals for part in "RI"
                    for word in ("--ac-probe", f"V{part}{signal[1:]}".upper())]
    code, output, errors = deck_check.run(
        [binary, *options, "-"], f"{circuit}\n{analysis['card']}\n.end\n")
    if code != 0:
        raise RuntimeError(errors.strip() or f"exit code {code}")
    # Values follow the last header line. Node names can hold commas inside quotes.
    header, *rows = output.splitlines()
    columns = list(zip(*([float(value) for value in row.split(",")] for row in rows)))
    if not columns or not all(math.isfinite(value) for column in columns for value in column):
        raise RuntimeError("no finite result")
    if kind == "tran":
        return {"x": columns[0], **dict(zip(signals, columns[1:]))}, errors
    if kind == "ac":
        pairs = zip(columns[1::2], columns[2::2])
        return {"x": columns[0],
                **{signal: [complex(*point) for point in zip(*pair)]
                   for signal, pair in zip(signals, pairs)}}, errors
    names = [name.lower() for name in header.split(",")]
    table = {"x": columns[0]}
    for signal in signals:
        first, second = nodes_of(signal)
        table[signal] = columns[names.index(first)]
        if second:
            table[signal] = [a - b for a, b in zip(table[signal], columns[names.index(second)])]
    return table, errors


def distance(text, first, second):
    difference = abs(first - second)
    return min(difference, 360 - difference) if text.startswith("phase") else difference


def message_of(error):
    """Return the first line of an error, without warnings."""
    lines = [line for line in str(error).splitlines() if "warning:" not in line]
    return re.sub(r"^spicecraft: (Parse error: )?", "", (lines or ["no message"])[0])


def state_of(message):
    return "fails" if RUN_ERROR.search(message) else "refused"


def check_written(name, deck, binary, mode):
    """Give SPICECraft the unchanged file. Return if it reads it, and the message."""
    options = [word for file in deck["files"] if file != deck["deck"] and mode == "strict"
               for word in ("--include", f"{file}={file}")]
    code, _, errors = deck_check.run([binary, *MODES[mode], *options, deck["deck"]],
                                     folder=FOLDER / name)
    if code == 0:
        return "imports", ""
    message = message_of(errors)
    return "refused" if state_of(message) == "refused" else "imports", message


def check_prepared(deck, circuit, binary, mode, reference):
    """Run each analysis of the prepared deck and compare it with the ngspice values.

    Return the state, the message or the first difference, and for each wrong measurement how
    many times the limit it is off."""
    state, message, wrong, ignored = "agrees", "", {}, set()
    first = ""
    for analysis in deck["analyses"]:
        card = analysis["card"]
        try:
            table, errors = spicecraft_table(binary, mode, circuit, analysis)
        except RuntimeError as error:
            result = state_of(message_of(error))
            if STATES.index(result) < STATES.index(state):
                state, message = result, message_of(error)
            continue
        ignored |= {line.split("warning: ", 1)[1] for line in errors.splitlines()
                    if "warning: " in line}
        for text in analysis["measure"]:
            expected, allowed = reference[card][text]
            try:
                value = measure(analysis_of(card), table, text)[0]
            except ValueError as error:
                wrong[f"{text} in {card}"] = None
                first = first or str(error)
                continue
            difference = distance(text, value, expected)
            if not difference <= allowed:
                times = wrong[f"{text} in {card}"] = float(f"{difference / allowed:.3g}")
                first = first or (f"{text} in {card} is {value:.6g}, ngspice {expected:.6g}, "
                                  f"{times:g} times the limit")
    if wrong:
        state, message = "differs", first
    return {"state": state, "message": message, "wrong": wrong, "ignored": len(ignored)}


def hashes(name, deck):
    """Return the files whose content is not the recorded one."""
    return [file for file, digest in deck["files"].items()
            if hashlib.sha256((FOLDER / name / file).read_bytes()).hexdigest() != digest]


def references(deck, circuit, program):
    """Return the fine ngspice values and the measurements that ngspice misses by default."""
    values, loose = {}, []
    # Some decks are in the dialect of LTspice. ngspice reads it only when told.
    flags = ["-D", f"ngbehavior={deck['ngbehavior']}"] if "ngbehavior" in deck else []
    for analysis in deck["analyses"]:
        card = analysis["card"]
        fine = reference_table(program, circuit, analysis, True, flags)
        usual = reference_table(program, circuit, analysis, False, flags)
        values[card] = {}
        for text in analysis["measure"]:
            value, allowed = measure(analysis_of(card), fine, text)
            values[card][text] = [float(f"{value:.9g}"), float(f"{allowed:.3g}")]
            try:
                other = measure(analysis_of(card), usual, text)[0]
            except ValueError:
                other = math.nan
            if not distance(text, value, other) <= allowed:
                loose.append(f"{text} in {card}: {other:.6g} with default settings, {value:.6g} with fine ones")
    return values, loose


def compare_references(name, old, new):
    """The recorded ngspice values must stay true."""
    return [f"{name}: {text} in {card} is recorded as {old.get(card, {}).get(text)}, now {value}"
            for card, values in new.items() for text, value in values.items()
            if text not in old.get(card, {})
            or not distance(text, old[card][text][0], value[0]) <= value[1] / 4]


def compare_states(name, old, new):
    """Return the faults and the other changes against the recorded states."""
    faults, notes = [], []
    for part, order in (("written", ("refused", "imports")), ("prepared", STATES)):
        for mode in MODES:
            before, after = old[part][mode], new[part][mode]
            ranks = [order.index(entry["state"]) for entry in (before, after)]
            text = f"{name}, {part}, {mode}: {after['state']}, recorded {before['state']}. {after['message']}"
            known = before.get("wrong", {})
            worse = [name for name, times in after.get("wrong", {}).items() if name not in known
                     or known[name] is not None and (times is None or times > 1.1 * known[name])]
            if ranks[1] < ranks[0]:
                faults.append(text)
            elif ranks[1] > ranks[0]:
                notes.append(text)
            elif worse:
                faults.append(f"{name}, {part}, {mode}: larger or new difference: {worse[0]}")
            elif after["message"] != before["message"]:
                notes.append(f"{text} Recorded message: {before['message']}")
    return faults, notes


def examine(name, deck, binary, program, recorded, recording):
    """Return the new record of one deck and the faults."""
    if changed := hashes(name, deck):
        return recorded, [f"{name}: changed file {', '.join(changed)}"]
    record, faults = dict(recorded), []
    try:
        circuit = "\n".join(prepare(FOLDER / name, deck["deck"], deck["files"]))
        values, loose = references(deck, circuit, program) if program else ({}, [])
    except (Refused, RuntimeError, ValueError) as error:
        return recorded, [f"{name}: {error}"]
    if program:
        if not recording:
            faults += compare_references(name, recorded.get("reference", {}), values)
        record.update(reference=values, ngspice_default=loose)
    if binary:
        written = {}
        for mode in MODES:
            state, message = check_written(name, deck, binary, mode)
            written[mode] = {"state": state, "message": message}
        record["written"] = written
        record["prepared"] = {mode: check_prepared(deck, circuit, binary, mode, record["reference"])
                              for mode in MODES}
    return record, faults


def line_of(name, deck, record):
    parts = [f"{name} ({deck['kind']})"]
    for part, title in (("written", "as written"), ("prepared", "circuit alone")):
        texts = []
        for mode in MODES:
            ignored = record[part][mode].get("ignored")
            texts.append(f"{mode} {record[part][mode]['state']}" +
                         (f" with {ignored} ignored fields" if ignored else ""))
        parts.append(f"{title}: " + ", ".join(texts))
    line = "; ".join(parts)
    messages = [record["prepared"][mode]["message"] for mode in ("strict", "default")]
    return line + "".join(f"; {text}" for text in dict.fromkeys(filter(None, messages)))


def counts(records):
    """Return the counts for the default and the strict mode, as in the table of EXTERNAL.md."""
    written = {mode: sum(record["written"][mode]["state"] == "imports" for record in records)
               for mode in MODES}
    states = {mode: collections.Counter(record["prepared"][mode]["state"] for record in records)
              for mode in MODES}
    rows = {"File read as written": [written[mode] for mode in MODES]}
    for title, wanted in (("Circuit imported", ("agrees", "differs", "fails")),
                          ("Circuit ran to the end", ("agrees", "differs")),
                          ("Circuit agrees with ngspice", ("agrees",)),
                          ("Circuit differs from ngspice", ("differs",)),
                          ("Circuit stopped during the run", ("fails",)),
                          ("Circuit refused", ("refused",))):
        rows[title] = [sum(states[mode][state] for state in wanted) for mode in MODES]
    return rows


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--binary", help="the spicecraft program")
    parser.add_argument("--ngspice", help="the ngspice 44.2 program")
    parser.add_argument("--record", action="store_true", help="write the results to recorded.json")
    parser.add_argument("--deck", action="append", help="only this deck, can be repeated")
    parser.add_argument("--jobs", type=int, default=2, help="number of programs at a time")
    options = parser.parse_args()
    if not options.binary and not options.ngspice:
        parser.error("choose --binary, --ngspice or both")
    programs = []
    for program in (options.binary, options.ngspice):
        path = program and shutil.which(program)
        if program and not path:
            parser.error(f"cannot run {program}")
        programs.append(path and str(Path(path).resolve()))
    decks = json.loads((FOLDER / "decks.json").read_text(encoding="utf-8"))
    path = FOLDER / "recorded.json"
    recorded = json.loads(path.read_text(encoding="utf-8")) if path.exists() else {}
    chosen = [name for name in decks if not options.deck or name in options.deck]
    faults, notes = [], []
    with concurrent.futures.ThreadPoolExecutor(options.jobs) as pool:
        results = dict(zip(chosen, pool.map(
            lambda name: examine(name, decks[name], *programs, recorded.get(name, {}), options.record),
            chosen)))
    for name, (record, wrong) in results.items():
        old = recorded.get(name, {})
        faults += wrong
        if options.binary and "prepared" in record:
            print(line_of(name, decks[name], record))
            if options.record:
                continue
            if "prepared" not in old:
                faults.append(f"{name}: no recorded state")
            elif not wrong:
                worse, changed = compare_states(name, old, record)
                faults += worse
                notes += changed
    if options.binary and all("prepared" in record for record, _ in results.values()):
        for title, row in counts([record for record, _ in results.values()]).items():
            print(f"{title}: {row[0]} of {len(chosen)} in default mode, {row[1]} in strict mode")
    for text in notes:
        print(f"CHANGED {text}")
    if options.record:
        recorded.update({name: record for name, (record, _) in results.items()})
        ordered = {name: recorded[name] for name in decks if name in recorded}
        with path.open("w", encoding="utf-8", newline="\n") as file:
            json.dump(ordered, file, indent=1, ensure_ascii=False)
            file.write("\n")
    for fault in faults:
        print(f"FAULT {fault}", file=sys.stderr)
    return 1 if faults else 0


if __name__ == "__main__":
    sys.exit(main())
