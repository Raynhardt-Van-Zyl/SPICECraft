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
                     "R1 a 0 1\n+ File = x", "V1 a 0 dc 0 file\n+ = \"x\"",
                     "V1 a 0 dc 0 fi\n* comment\n\n+ le=\"x\"", ".model m d_state(state_file=\"x\")",
                     "V1 a 0 dc 0 fi\\\nle=\"x\"", ".include deck.cir"):
            with self.subTest(card), self.assertRaises(check.Refused):
                self.prepared(f"title\n{card}\n")

    def test_files_that_include_each_other_are_refused(self):
        with self.assertRaisesRegex(check.Refused, "b.lib:1: file that includes itself: a.lib"):
            self.prepared("title\n.include a.lib\n", ("deck.cir", "a.lib", "b.lib"),
                          {"a.lib": ".include b.lib\n", "b.lib": ".include a.lib\n"})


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
        for output in ("a,b\nnan,2\n", "a,b\n", ""):
            self.assertEqual(self.result(output=output)["state"], "fails", output)
        refused = self.result(1, "", "spicecraft: warning: a.cir:2: x\nspicecraft: a.cir:3: bad 'R1'\n")
        self.assertEqual((refused["state"], refused["message"]), ("refused", "a.cir:3: bad 'R1'"))
        failed = self.result(1, "", "spicecraft: warning: a.cir:2: x\nspicecraft: Singular matrix\n")
        self.assertEqual((failed["state"], failed["message"]), ("fails", "Singular matrix"))

    def test_ignored_fields_are_counted_once(self):
        warning = "spicecraft: warning: a.cir:2: x\nspicecraft: warning: a.cir:3: y\n"
        self.assertEqual(self.result(errors=warning + warning)["ignored"], 2)
        self.assertEqual(self.result()["ignored"], 0)

    def test_only_a_fault_of_the_run_is_no_refusal(self):
        for message, state in (
                ("Solver error: transient solve failed at t=1 s: Convergence failed", "fails"),
                ("Analysis error: a.cir:9: transient reached the 100000 step limit", "fails"),
                ("Analysis error: a.cir:9: inconsistent .TRAN UIC voltage for 'C1'", "refused"),
                ("no result after 180 s", "fails"),
                ("the command does not execute .CONTROL blocks", "refused")):
            self.assertEqual(check.state_of(message), state, message)

    @staticmethod
    def record(written="imports", prepared="agrees", wrong=None):
        entry = {"state": prepared, "message": "", "wrong": wrong or {}}
        return {"written": dict.fromkeys(check.MODES, {"state": written, "message": ""}),
                "prepared": dict.fromkeys(check.MODES, entry)}

    def test_every_changed_state_is_a_fault(self):
        good, refused = self.record(), self.record("refused", "refused")
        self.assertEqual(check.compare_states("a", good, good), ([], []))
        self.assertEqual([len(part) for part in check.compare_states("a", good, refused)], [4, 0])
        better = check.compare_states("a", refused, good)[0]
        self.assertEqual(len(better), 4)
        for fault in better:
            self.assertIn("Record it again", fault)
        old = self.record(prepared="differs", wrong={"x": 2.0})
        for wrong, faults in (({"x": 2.1}, 0), ({"x": 1.0}, 0), ({"x": 2.3}, 2), ({"x": None}, 2),
                              ({"x": 2.0, "y": 1.1}, 2), ({}, 2)):
            new = self.record(prepared="differs", wrong=wrong)
            self.assertEqual(len(check.compare_states("a", old, new)[0]), faults, wrong)
        ignored = self.record()
        ignored["prepared"] = {mode: {**entry, "ignored": 3} for mode, entry in good["prepared"].items()}
        self.assertIn("3 ignored fields, recorded 0", check.compare_states("a", good, ignored)[0][0])
        renamed = self.record()
        renamed["written"] = dict.fromkeys(check.MODES, {"state": "imports", "message": "new"})
        self.assertEqual([len(part) for part in check.compare_states("a", good, renamed)], [0, 2])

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
        page = (check.FOLDER.parents[1] / "EXTERNAL.md").read_text(encoding="utf-8")
        folders = {path.name for path in check.FOLDER.iterdir() if path.is_dir()}
        self.assertEqual(set(decks), folders)
        for name, deck in decks.items():
            folder = check.FOLDER / name
            present = {path.relative_to(folder).as_posix() for path in folder.rglob("*") if path.is_file()}
            notice = {"NOTICE"} if deck["license"].startswith("CC-BY") else set()
            self.assertEqual(present, {*deck["files"], "LICENSE", *notice}, name)
            for file in notice:
                self.assertIn(deck["author"], (folder / file).read_text(encoding="utf-8"))
            self.assertIn(f"[{deck['author']}]({deck['source']})", page)
            self.assertEqual(check.changed_files(name, deck), [])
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


class Commands(unittest.TestCase):
    """What the two programs are asked to do."""

    TRAN = {"card": ".tran 1u 1m uic", "step": "2n", "measure": ["value v(a) 0"]}

    def spicecraft(self, mode, analysis, output):
        with mock.patch.object(check.deck_check, "run", return_value=(0, output, "")) as run:
            check.spicecraft_table("program", mode, "R1 a 0 1", analysis)
        return run.call_args.args

    def test_spicecraft_gets_the_card_the_mode_and_the_step_limit(self):
        command, deck = self.spicecraft("strict", self.TRAN, "t,a\n0,1\n")
        self.assertEqual(command, ["program", "--strict", "--tran-max-steps", "10000000",
                                   "--tran-probe", "V(A)", "-"])
        self.assertEqual(deck, "R1 a 0 1\n.tran 1u 1m uic\n.end\n")
        self.assertEqual(self.spicecraft("default", Results.DECK["analyses"][0], "a\n1\n")[0],
                         ["program", "-"])

    def ngspice(self, card, fine):
        def run(program, circuit, commands, folder, options, flags):
            Path(folder, "table.dat").write_text("0 1\n")
            calls.append((commands.splitlines()[2], options))
            return "", ""

        calls = []
        with mock.patch.object(check.deck_check, "ngspice", side_effect=run):
            check.reference_table("program", "", {**self.TRAN, "card": card}, fine)
        return calls[0]

    def test_ngspice_gets_uic_and_the_fine_step(self):
        fine = check.deck_check.OPTIONS
        self.assertEqual(self.ngspice(".tran 1u 1m uic", True), ("tran 2n 1m 0 2n uic", fine))
        self.assertEqual(self.ngspice(".tran 1u 1m", True), ("tran 2n 1m 0 2n", fine))
        self.assertEqual(self.ngspice(".tran 1u 1m uic", False), ("tran 1u 1m uic", ""))
        self.assertEqual(self.ngspice(".tran 0 1m 0 5n uic", False), ("tran 5n 1m 0 5n uic", ""))

    def test_the_unchanged_file_is_read_in_its_folder(self):
        deck = {"deck": "a.cir", "files": {"a.cir": "", "b.lib": ""}}
        for mode, code, errors, state, command in (
                ("default", 0, "", "imports", ["program", "a.cir"]),
                ("strict", 1, "spicecraft: a.cir:2: bad", "refused",
                 ["program", "--strict", "--include", "b.lib=b.lib", "a.cir"]),
                ("default", 1, "spicecraft: Solver error: x", "imports", ["program", "a.cir"])):
            with mock.patch.object(check.deck_check, "run", return_value=(code, "", errors)) as run:
                self.assertEqual(check.check_written("deck", deck, "program", mode)[0], state)
            self.assertEqual(run.call_args.args[0], command)
            self.assertEqual(run.call_args.kwargs["folder"], check.FOLDER / "deck")


class Main(unittest.TestCase):
    """The complete check on one small deck, with fixed results of both programs."""

    GOOD = (0, "a\n1\n", "")

    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)
        self.enterContext(mock.patch.object(check, "FOLDER", self.folder))
        Path(self.folder, "a").mkdir()
        self.write(b"title\nR1 a 0 1\n.end\n")
        self.theirs = "0 1\n"

    def write(self, content, digest=None):
        self.folder.joinpath("a", "a.cir").write_bytes(content)
        files = {"a.cir": digest or hashlib.sha256(content).hexdigest()}
        self.folder.joinpath("decks.json").write_text(json.dumps({"a": {**Results.DECK, "files": files}}))

    def check(self, *options, ours=GOOD):
        def ngspice(program, circuit, commands, folder, **_):
            Path(folder, "table.dat").write_text(self.theirs)
            return "", ""

        output = io.StringIO()
        with mock.patch.object(sys, "argv", ["", *options]), \
                mock.patch.object(check.deck_check, "run", return_value=ours), \
                mock.patch.object(check.deck_check, "ngspice", side_effect=ngspice), \
                contextlib.redirect_stdout(output), contextlib.redirect_stderr(output):
            try:
                code = check.main()
            except SystemExit as stop:
                code = stop.code
        return code, output.getvalue()

    OURS = "--binary", sys.executable
    BOTH = *OURS, "--ngspice", sys.executable

    def test_the_recorded_result_passes(self):
        self.assertEqual(self.check(*self.BOTH, "--record")[0], 0)
        self.assertEqual(self.check(*self.BOTH)[0], 0)
        code, output = self.check(*self.OURS)
        self.assertEqual(code, 0, output)
        self.assertIn("Circuit agrees with ngspice: 1 of 1 in default mode, 1 in strict mode", output)

    def test_a_worse_result_fails(self):
        self.check(*self.BOTH, "--record")
        for ours, message in (((0, "a\n2\n", ""), "FAULT a, prepared, default: differs"),
                              ((1, "", "spicecraft: a.cir:2: bad"), "FAULT a, written, strict: refused"),
                              ((None, "", "no result after 180 s"), "FAULT a, prepared, strict: fails")):
            code, output = self.check(*self.OURS, ours=ours)
            self.assertEqual(code, 1)
            self.assertIn(message, output)

    def test_a_better_result_fails_until_it_is_recorded(self):
        self.check(*self.BOTH, "--record", ours=(0, "a\n2\n", ""))
        code, output = self.check(*self.OURS)
        self.assertEqual(code, 1)
        self.assertIn("a, prepared, default: agrees, recorded differs. Record it again", output)
        self.check(*self.OURS, "--record")
        self.assertEqual(self.check(*self.OURS)[0], 0)

    def test_another_ngspice_value_fails(self):
        self.check(*self.BOTH, "--record")
        self.theirs = "0 1.0005\n"
        code, output = self.check("--ngspice", sys.executable)
        self.assertEqual(code, 1)
        self.assertIn("FAULT a: value v(a) in .op is recorded as [1.0, 0.0011], now", output)

    def test_missing_records_fail(self):
        code, output = self.check(*self.OURS)
        self.assertEqual(code, 1)
        self.assertIn("FAULT a: no recorded ngspice values", output)
        self.check("--ngspice", sys.executable, "--record")
        code, output = self.check(*self.OURS)
        self.assertEqual(code, 1)
        self.assertIn("FAULT a: no recorded state", output)

    def test_an_unknown_deck_is_an_error(self):
        code, output = self.check(*self.OURS, "--deck", "nope")
        self.assertEqual(code, 2)
        self.assertIn("unknown deck nope", output)

    def test_a_bad_file_never_runs(self):
        self.check(*self.BOTH, "--record")
        unsafe = b"title\n.include a.cir\n"
        for content, digest, message in ((b"new", "old", "changed file a.cir"),
                                         (unsafe, None, "a.cir:2: file that includes itself")):
            self.write(content, digest)
            with mock.patch.object(check, "check_written", side_effect=AssertionError), \
                    mock.patch.object(check, "references", side_effect=AssertionError):
                code, output = self.check(*self.BOTH)
            self.assertEqual(code, 1)
            self.assertIn(f"FAULT a: {message}", output)
        self.folder.joinpath("a", "a.cir").unlink()
        code, output = self.check(*self.BOTH, "--record")
        self.assertEqual(code, 1)
        self.assertIn("FAULT a: missing file a.cir", output)


if __name__ == "__main__":
    unittest.main()
