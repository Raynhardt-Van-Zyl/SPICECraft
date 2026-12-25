"""Tests of the comparison with decks from other people, without any simulator."""

import contextlib
import hashlib
import io
import json
import math
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import external_check as check

DECK = """V1 this title looks like a source
V1 in 0 1
R1 in out 1k ; load
.options reltol=1
+ abstol=1
.param a=1
+ b=2
.include "models/parts.lib"
.control
shell touch harm
.endc
.tran 1u 1m
.end
shell text after the end
"""


class Prepare(unittest.TestCase):
    def prepared(self, deck, files=("deck.cir",), more={}):
        with tempfile.TemporaryDirectory() as folder:
            for name, text in {"deck.cir": deck, **more}.items():
                path = Path(folder, name)
                path.parent.mkdir(exist_ok=True)
                path.write_text(text, encoding="utf-8")
            return check.prepare(folder, "deck.cir", files)

    def test_only_the_circuit_stays_on_its_lines(self):
        lines = self.prepared(DECK, ("deck.cir", "models/parts.lib"),
                              {"models/parts.lib": ".model d d\n"})
        self.assertEqual(lines, [
            "*", "V1 in 0 1", "R1 in out 1k ; load", "*", "*", ".param a=1", "+ b=2", "*", "*",
            "*", "*", "*", ".model d d"])

    def test_a_command_in_an_included_file_is_removed(self):
        lines = self.prepared("*\n.include a.lib\n", ("deck.cir", "a.lib"),
                              {"a.lib": ".control\nshell x\n.endc\n*#shell y\nR1 a 0 1\n"})
        self.assertEqual([line for line in lines if line != "*"], ["R1 a 0 1"])

    def test_unsafe_cards_are_refused(self):
        for card in (".include ../deck.cir", ".include /etc/passwd", ".include C:/x.lib",
                     ".lib other.lib", ".csparam a=1", ".control", "A1 a b model",
                     "V1 a 0 dc 0 file=\"x\"", ".model m filesource(file=\"x\")",
                     "R1 a 0 1\n+ File = x"):
            with self.subTest(card), self.assertRaises(check.Refused):
                self.prepared(f"title\n{card}\n")


class Measure(unittest.TestCase):
    TIMES = [index / 1000 for index in range(4001)]
    SINE = {"x": TIMES, "v(a)": [1 + 2 * math.sin(2 * math.pi * time) for time in TIMES]}

    def test_transient_values(self):
        for text, value, limit in (
                ("max v(a) 0 4", 3, 0.03), ("min v(a) 0 4", -1, 0.03), ("mean v(a) 1 3", 1, 0.03),
                ("rms v(a) 1 3", math.sqrt(3), 0.03), ("swing v(a) 1 3", 4, 0.08),
                ("value v(a) 0.25", 3, 0.03), ("frequency v(a) 1 0.5 4", 1, 0.005),
                ("event v(a) 1 fall 2 500m", 1.5, 0.01), ("event v(a) 2 rise 1 900m", 13 / 12, 0.00183)):
            with self.subTest(text):
                result, allowed = check.measure("tran", self.SINE, text)
                self.assertAlmostEqual(result, value, 4)
                self.assertAlmostEqual(allowed, limit, 4)

    def test_a_missing_event_is_an_error(self):
        for text in ("event v(a) 9 rise 1 0", "frequency v(a) 9 0 4", "value v(a) 5"):
            with self.subTest(text), self.assertRaises(ValueError):
                check.measure("tran", self.SINE, text)

    def test_ac_and_bias_values(self):
        table = {"x": [1, 10], "v(a)": [2j, -4]}
        self.assertEqual(check.measure("ac", table, "gain v(a) 10"), (4, 0.02 + 4e-6))
        self.assertEqual(check.measure("ac", table, "phase v(a) 1"), (90, 0.3))
        self.assertEqual(check.measure("op", {"x": [5], "v(a)": [5]}, "value v(a)"), (5, 0.0051))
        self.assertAlmostEqual(check.distance("phase v(a) 1", -179.9, 179.9), 0.2)


class Results(unittest.TestCase):
    DECK = {"kind": "filter", "deck": "a.cir", "files": {},
            "analyses": [{"card": ".op", "measure": ["value v(a)"]}]}
    REFERENCE = {".op": {"value v(a)": [1.0, 0.01]}}

    def result(self, code=0, output="a,b\n1,2\n", errors=""):
        with mock.patch.object(check.deck_check, "run", return_value=(code, output, errors)):
            return check.check_prepared(self.DECK, "", "spicecraft", "default", self.REFERENCE)

    def test_states(self):
        self.assertEqual(self.result()["state"], "agrees")
        differs = self.result(output="a,b\n1.02,2\n")
        self.assertEqual((differs["state"], differs["wrong"]), ("differs", {"value v(a) in .op": 2.0}))
        self.assertEqual(self.result(output="a,b\nnan,2\n")["state"], "fails")
        refused = self.result(1, "", "spicecraft: warning: a.cir:2: x\nspicecraft: a.cir:3: bad 'R1'\n")
        self.assertEqual((refused["state"], refused["message"]), ("refused", "a.cir:3: bad 'R1'"))
        failed = self.result(1, "", "spicecraft: warning: a.cir:2: x\nspicecraft: Singular matrix\n")
        self.assertEqual((failed["state"], failed["message"]), ("fails", "Singular matrix"))

    def test_only_a_fault_of_the_run_is_no_refusal(self):
        for message, state in (
                ("Solver error: transient solve failed at t=1 s: Convergence failed", "fails"),
                ("Analysis error: a.cir:9: transient reached the 100000 step limit", "fails"),
                ("Analysis error: a.cir:9: inconsistent .TRAN UIC voltage for 'C1'", "refused"),
                ("the command does not execute .CONTROL blocks", "refused")):
            self.assertEqual(check.state_of(message), state, message)

    @staticmethod
    def record(written="imports", prepared="agrees", wrong=None):
        entry = {"state": prepared, "message": "", "wrong": wrong or {}}
        return {"written": dict.fromkeys(check.MODES, {"state": written, "message": ""}),
                "prepared": dict.fromkeys(check.MODES, entry)}

    def test_only_a_worse_deck_is_a_fault(self):
        good, refused = self.record(), self.record("refused", "refused")
        self.assertEqual(check.compare_states("a", good, good), ([], []))
        self.assertEqual([len(part) for part in check.compare_states("a", good, refused)], [4, 0])
        self.assertEqual([len(part) for part in check.compare_states("a", refused, good)], [0, 4])
        old = self.record(prepared="differs", wrong={"x": 2.0})
        for wrong, faults in (({"x": 2.1}, 0), ({"x": 1.0}, 0), ({"x": 2.3}, 2), ({"x": None}, 2),
                              ({"x": 2.0, "y": 1.1}, 2)):
            new = self.record(prepared="differs", wrong=wrong)
            self.assertEqual(len(check.compare_states("a", old, new)[0]), faults, wrong)

    def test_counts(self):
        records = [self.record(), self.record("refused", "refused"), self.record(prepared="differs"),
                   self.record(prepared="fails")]
        rows = check.counts(records)
        self.assertEqual([row[0] for row in rows.values()], [3, 3, 2, 1, 1, 1, 1])

    def test_a_changed_reference_is_a_fault(self):
        old = {".op": {"value v(a)": [1.0, 0.01]}}
        self.assertEqual(check.compare_references("a", old, {".op": {"value v(a)": [1.002, 0.01]}}), [])
        self.assertEqual(len(check.compare_references("a", old, {".op": {"value v(a)": [1.003, 0.01]}})), 1)
        self.assertEqual(len(check.compare_references("a", {}, old)), 1)


class Files(unittest.TestCase):
    """The real list, and a changed file in a copy of it."""

    def test_the_list_is_complete(self):
        decks = json.loads((check.FOLDER / "decks.json").read_text(encoding="utf-8"))
        recorded = json.loads((check.FOLDER / "recorded.json").read_text(encoding="utf-8"))
        self.assertEqual(list(decks), list(recorded))
        folders = {path.name for path in check.FOLDER.iterdir() if path.is_dir()}
        self.assertEqual(set(decks), folders)
        for name, deck in decks.items():
            folder = check.FOLDER / name
            present = {path.relative_to(folder).as_posix() for path in folder.rglob("*") if path.is_file()}
            self.assertEqual(present, {*deck["files"], "LICENSE"}, name)
            self.assertEqual(check.hashes(name, deck), [])
            for key in ("source", "version", "retrieved", "author", "license", "changes"):
                self.assertTrue(deck[key], (name, key))
            text = "\n".join(check.prepare(folder, deck["deck"], deck["files"])).lower()
            for word in ("shell", ".control", "wrdata", ".include"):
                self.assertNotIn(word, text)

    def test_the_document_has_the_recorded_counts(self):
        recorded = json.loads((check.FOLDER / "recorded.json").read_text(encoding="utf-8"))
        text = (check.FOLDER.parents[1] / "EXTERNAL.md").read_text(encoding="utf-8")
        for title, row in check.counts(recorded.values()).items():
            self.assertIn(f"| {title} | {row[0]} | {row[1]} |\n", text)

    def test_a_changed_file_stops_the_check(self):
        with tempfile.TemporaryDirectory() as folder, mock.patch.object(check, "FOLDER", Path(folder)):
            Path(folder, "a").mkdir()
            Path(folder, "a", "a.cir").write_bytes(b"new")
            decks = {"a": {**Results.DECK, "files": {"a.cir": hashlib.sha256(b"old").hexdigest()}}}
            Path(folder, "decks.json").write_text(json.dumps(decks))
            errors = io.StringIO()
            with mock.patch.object(sys, "argv", ["", "--binary", sys.executable]), \
                    mock.patch.object(check.deck_check, "run", side_effect=AssertionError), \
                    contextlib.redirect_stderr(errors):
                self.assertEqual(check.main(), 1)
            self.assertIn("changed file a.cir", errors.getvalue())


if __name__ == "__main__":
    unittest.main()
