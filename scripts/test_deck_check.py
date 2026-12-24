"""Tests of the deck comparison with fixed results of both programs."""

import concurrent.futures
import contextlib
import io
import math
import shutil
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import deck_check

DECK = """Title of a user
V1 a 0 1
.op
.meas op level FIND V(a)
.end
"""


class CompareDeck(unittest.TestCase):
    def faults(self, notes, ours=1.0, theirs=1.0):
        rows = [["name", "value"], ["level", str(ours)]]
        with tempfile.TemporaryDirectory() as folder, \
                mock.patch.object(deck_check, "spicecraft", return_value=rows), \
                mock.patch.object(deck_check, "measure", return_value=({"level": theirs}, "")):
            path = Path(folder, "deck.cir")
            path.write_text(DECK + notes, encoding="utf-8")
            return deck_check.compare_deck(path, "", "")[1]

    def test_a_check_fails_beyond_its_limit(self):
        self.assertEqual(self.faults("* CHECK level 1e-2\n", 1.009), [])
        self.assertEqual(len(self.faults("* CHECK level 1e-2\n", 1.011)), 1)
        self.assertEqual(len(self.faults("* CHECK level 1e-2\n", float("nan"))), 1)

    def test_a_known_difference_must_stay_in_its_range(self):
        note = "* KNOWN level 0.1 0.3 #155\n"
        self.assertEqual(self.faults(note, 1.2), [])
        for ours in (1.0, 1.05, 1.4):
            self.assertEqual(len(self.faults(note, ours)), 1, ours)

    def test_each_measurement_needs_one_note(self):
        for notes in ("", "* CHECK other 1e-2\n", "* CHECK level 1 \n",
                      "* CHECK level 1\n* KNOWN level 0 1 #1\n"):
            self.assertIn("needs one CHECK or KNOWN", self.faults(notes)[0])


class CompareRandom(unittest.TestCase):
    """The random circuit has two compared nodes, both at 1 V."""

    def result(self, change=lambda bias, signals: None):
        header = ["Frequency (Hz)"] + [f"{name}_{part}" for name in ("a", "b")
                                       for part in ("mag (V)", "phase (deg)")]
        bias = [["a", "b"], ["1", "1"]]
        signals = [header, ["100", "1", "0", "1", "0"], ["1000", "1e-40", "0", "1e-40", "0"]]
        change(bias, signals)
        reference = {"a": 1.0, "b": 1.0}, [[100.0, 1, 0, 1, 0], [1000.0, 1e-60, 0, 1e-60, 0]]
        with mock.patch.object(deck_check, "spicecraft", side_effect=[bias, signals]), \
                mock.patch.object(deck_check, "random_circuit", return_value=(["in", "a", "b"], "")), \
                mock.patch.object(deck_check, "random_tables", return_value=reference):
            return deck_check.compare_random(1, "", "")

    def test_rounding_far_below_the_signal_agrees(self):
        self.assertEqual(self.result(), "agrees")

    def test_every_wrong_or_missing_value_is_a_fault(self):
        def put(table, row, column, text):
            def change(*tables):
                tables[table][row][column] = text
            return change

        for change in (put(0, 1, 0, "1.01"), put(0, 1, 1, "nan"), put(1, 1, 0, "101"),
                       put(1, 1, 1, "nan"), put(1, 1, 3, "1.01"), put(1, 2, 3, "1e-9"),
                       lambda bias, signals: signals.pop()):
            self.assertNotIn(self.result(change), deck_check.RESULTS)

    def test_an_error_is_a_fault_unless_neither_program_finds_a_bias(self):
        for text, reference, wrong in [("Convergence failed", None, False),
                                       ("Convergence failed", ({}, []), True),
                                       ("a panic", None, True)]:
            with mock.patch.object(deck_check, "spicecraft", side_effect=RuntimeError(text)), \
                    mock.patch.object(deck_check, "random_tables", return_value=reference):
                result = deck_check.compare_random(1, "", "")
            self.assertEqual(result not in deck_check.RESULTS, wrong, text)


NOTES = """\
* PROBE V(a)
* CHECK steps 4
* CHECK error 0.1
* FINE .tran 1 3000m 0 0.1
"""


def stopped(steps, time):
    """Return the error message of a run at its step limit."""
    return (f"spicecraft: Analysis error: transient reached the {steps} step limit at t={time} s "
            "before stop time 4 s. Shorten the run")


class CompareTrace(unittest.TestCase):
    """The reference is 1 V for 4 s."""

    def compare(self, notes=NOTES, samples=((0, 1), (4, 1)), program=None, error=None, code=1,
                voltage=lambda time: 1.0):
        def fake_ngspice(program, circuit, commands, folder):
            self.cards = circuit.splitlines()
            Path(folder, "trace.dat").write_text(
                "".join(f"{time} {value}\n" for time, value in samples))
            return "", error or ""

        output = "time,V(a)\n" + "".join(f"{time},{value}\n" for time, value in samples)
        result = (code, output, error) if error else (0, output, "")
        reference = {"deck": lambda: (voltage, [0, 1, 2, 3, 4])}
        with tempfile.TemporaryDirectory() as folder, \
                mock.patch.object(deck_check, "REFERENCES", reference), \
                mock.patch.object(deck_check, "ngspice", side_effect=fake_ngspice), \
                mock.patch.object(deck_check, "run", return_value=result) as self.run_deck:
            path = Path(folder, "deck.cir")
            path.write_text("* title\nV1 a 0 1\n.tran 1 4\n.end\n" + notes, encoding="utf-8")
            return deck_check.compare_trace(path, "spicecraft", program)

    def faults(self, *arguments, **options):
        return self.compare(*arguments, **options)[1]

    def assert_fault(self, text, *arguments, **options):
        faults = self.faults(*arguments, **options)
        self.assertEqual(len(faults), 1, (arguments, options))
        self.assertIn(text, faults[0])

    def test_the_error_is_measured_at_samples_and_at_points_of_the_reference(self):
        self.assertEqual(self.faults(), [])
        self.assertEqual(self.faults(samples=[(0, 1), (2.5, 1.09), (4, 1)]), [])
        for samples in ([(0, 1), (2.5, 1.11), (4, 1)], [(0, 0.8), (1, 1), (4, 1)]):
            self.assert_fault("error: ", samples=samples)
        # The straight line between two exact samples can miss the reference.
        values = deck_check.trace_values([0, 4], [0, 0], {"error": (1, 0)},
                                         lambda time: time * (4 - time), [0, 1, 2, 3, 4])
        self.assertEqual(values, {"error": 4})
        # The last sample counts too.
        values = deck_check.trace_values([0, 4], [0, 1], {"error": (1, 0)},
                                         lambda time: 0, [0, 1, 2, 3, 4])
        self.assertEqual(values, {"error": 1})
        # A table that ends early has no value after its end.
        values = deck_check.trace_values([0, 2], [0, 2], {"error": (1, 0)},
                                         lambda time: time, [0, 1, 2, 3, 4])
        self.assertEqual(values, {"error": 0})

    def test_the_error_can_begin_later(self):
        late = NOTES.replace("error 0.1", "error 0.1 from 2")
        self.assertEqual(self.faults(late, [(0, 9), (2, 1), (4, 1)]), [])
        for value in (0.8, 1.2):
            self.assert_fault("error: ", late, [(0, 1), (2, value), (4, 1)])

    def test_the_step_limit_goes_to_the_program(self):
        self.compare()
        self.assertEqual(self.run_deck.call_args.args[0],
                         ["spicecraft", "--strict", "--tran-probe", "V(a)", "--tran-max-steps",
                          "4", "-"])
        self.assertEqual(self.faults(samples=[(i, 1) for i in range(5)]), [])
        self.assert_fault("steps: 5 of 4", samples=[(i * 0.8, 1) for i in range(6)])

    def test_mean_crossing_and_period(self):
        times, values = [0, 1, 2, 3, 4, 5, 6], [-1, 4, -1, 1, -1, 1, 1]
        reference = deck_check.straight_lines(list(zip(times, values)))
        limits = {"mean": (1, 0.5), "crossing": (1, 0.5), "period": (1, 2)}
        result = deck_check.trace_values(times, values, limits, reference, times)
        self.assertAlmostEqual(result["mean"], 4 / 6 - 0.5)
        self.assertAlmostEqual(result["crossing"], 0.2)
        # The upward crossings are at 0.2, 2.5 and 4.5 s.
        self.assertAlmostEqual(result["period"], 0.15)
        # A table of ngspice can start later.
        self.assertEqual(deck_check.trace_values([2, 4], [1, 3], {"mean": (1, 0)}, None, None),
                         {"mean": 2})
        del limits["mean"]
        flat = deck_check.trace_values([0, 1], [1, 1], limits, lambda time: 1, [0, 1])
        self.assertEqual(flat, {"crossing": math.inf, "period": math.inf})

    def test_a_sample_at_the_level_is_one_crossing(self):
        self.assertEqual(deck_check.crossings([0, 1, 2], [-1, 0, 1], 0), [(1, True)])
        self.assertEqual(deck_check.crossings([0, 1, 2], [1, 0, -1], 0), [(1, False)])
        self.assertEqual(deck_check.crossings([0, 1, 2], [1, 0, 1], 0), [])

    def test_the_period_needs_all_cycles(self):
        def wave(time):
            return math.cos(2 * math.pi * time)

        def period(voltage):
            values = [voltage(time) for time in times]
            return deck_check.trace_values(times, values, {"period": (1, 1)}, wave, points)["period"]

        # The reference can be longer than the table.
        points = [i / 40 for i in range(1601)]
        times = points[:801]
        self.assertAlmostEqual(period(wave), 0)
        # A small error of the period can move one crossing over the end.
        self.assertLess(period(lambda time: wave(time * 1.04)), 0.05)
        for voltage in (lambda time: wave(time) if time < 3 else 0,
                        lambda time: wave(time) if time < 18 else 0,
                        lambda time: wave(time) if time > 3 else 1,
                        lambda time: wave(time) * math.exp(-time / 2),
                        lambda time: wave(time) * 0.4,
                        lambda time: max(wave(time), -0.4),
                        lambda time: min(wave(time), 0.4),
                        lambda time: wave(time * 1.2)):
            self.assertRaisesRegex(RuntimeError, "the voltage rises", period, voltage)
        self.assertRaisesRegex(RuntimeError, "the first cycle begins at 0.25 s, not at 0.75 s",
                               period, lambda time: -wave(time))

    def test_a_table_without_its_cycles_is_a_fault_of_the_deck(self):
        flat = NOTES.replace("error 0.1", "period 0.1 of 1")
        with mock.patch.object(deck_check, "check_cycles", side_effect=RuntimeError("cycles")):
            self.assert_fault("cycles", flat)

    def test_a_known_period_replaces_the_check_of_the_cycles(self):
        wave = [math.cos(2 * math.pi * i / 40) for i in range(161)]
        note = NOTES.replace("steps 4", "steps 160").replace("error 0.1", "period 0.1 of 0.7")
        note += "* KNOWN period 0.25 0.35 #155\n"
        for values, wrong in ((wave, 0), ([1] * 161, 1),
                              ([math.cos(2 * math.pi * i / 28) for i in range(161)], 1)):
            samples = [(i / 40, value) for i, value in enumerate(values)]
            self.assertEqual(len(self.faults(note, samples)), wrong)

    def test_a_known_error_must_stay_in_its_range_beyond_the_limit(self):
        note = NOTES + "* KNOWN error 0.2 0.4 #155\n"
        self.assertEqual(self.faults(note, [(0, 1.3), (4, 1)]), [])
        for value in (1, 1.15, 1.5):
            self.assert_fault("allowed 0.2 to 0.4", note, [(0, value), (4, 1)])

    def test_a_known_stop_must_stay(self):
        note = NOTES + "* STOPS error 0.2 after 1 #155\n"
        part = [(0, 1), (0.5, 1.15), (1, 1), (1.5, 1), (2, 1)]
        lines, faults = self.compare(note, part, error=stopped(4, 2))
        self.assertEqual((len(lines), faults), (1, []))
        self.assert_fault("Remove its STOPS note", note)
        self.assert_fault("limit of 4 steps", samples=part, error=stopped(4, 2))
        # A run that stays near its start is another fault.
        early = [(time / 4, value) for time, value in part]
        self.assert_fault("stops at 0.5 s, before 1.0 s", note, early, error=stopped(4, 0.5))

    def test_only_the_step_limit_of_the_deck_is_a_known_stop(self):
        note = NOTES + "* STOPS error 0.2 after 1 #155\n"
        part = [(0, 1), (0.5, 1), (1, 1), (1.5, 1), (2, 1)]
        for error in ("a panic", stopped(40, 2), stopped(14, 2),
                      "transient step limit 1e-12 s cannot advance time at t=2 s",
                      "transient step limit must be at least 1"):
            self.assert_fault("SPICECraft: exit code 1", note, part, error=error)
        for code in (None, 2, 101):
            self.assert_fault("SPICECraft: exit", note, part, error=stopped(4, 2), code=code)

    def test_the_part_before_a_known_stop_is_compared(self):
        note = NOTES + "* STOPS error 0.2 after 1 #155\n"
        for text, samples in (
                ("error: 0.3 of 0.2", [(0, 1), (0.5, 1), (1, 1.3), (1.5, 1), (2, 1)]),
                ("error: 2 of 0.2", [(0, -1), (0.5, -1), (1, -1), (1.5, -1), (2, -1)]),
                ("not a finite number", [(0, 1), (0.5, 1), (1, "nan"), (1.5, 1), (2, 1)]),
                ("empty", []),
                ("starts at", [(0.1, 1), (0.5, 1), (1, 1), (1.5, 1), (2, 1)]),
                ("has 3 steps", [(0, 1), (0.5, 1), (1, 1), (2, 1)]),
                ("ends at 1.9", [(0, 1), (0.5, 1), (1, 1), (1.5, 1), (1.9, 1)])):
            self.assert_fault(text, note, samples, error=stopped(4, 2))
        # The mean of the reference belongs to the same part of the run.
        note = NOTES.replace("error 0.1", "mean 0.1 of 7") + "* STOPS mean 0.2 after 1 #155\n"
        for value, wrong in ((1.1, 0), (0.9, 0), (1.3, 1), (0, 1)):
            samples = [(i / 2, value) for i in range(5)]
            self.assertEqual(len(self.faults(note, samples, error=stopped(4, 2))), wrong, value)
        ramp = [(i / 2, i / 2) for i in range(5)]
        self.assertEqual(self.faults(note, ramp, error=stopped(4, 2), voltage=float), [])
        # A limit that begins after the stop does not hide an error before it.
        note = NOTES.replace("error 0.1", "error 0.1 from 3") + "* STOPS error 0.2 after 1 #155\n"
        samples = [(0, 1), (0.5, 1), (1, 1.3), (1.5, 1), (2, 1)]
        self.assert_fault("error: 0.3 of 0.2", note, samples, error=stopped(4, 2))

    def test_a_run_needs_all_its_samples(self):
        for text, samples in (
                ("ends at", [(0, 1), (3, 1)]), ("ends at", [(0, 1), (3.9999, 1)]),
                ("ends at", [(0, 1), (4.0001, 1)]), ("starts at", [(0.1, 1), (4, 1)]),
                ("not a finite number", [(0, 1), (2, "nan"), (4, 1)]),
                ("not a finite number", [(0, 1), (2, "inf"), (4, 1)]),
                ("not complete", [(0, 1), (4, "")]), ("empty", []),
                ("do not increase", [(0, 1), (2, 1), (2, 1), (4, 1)]),
                ("do not increase", [(0, 1), (3, 1), (2, 1), (4, 1)])):
            self.assert_fault(text, samples=samples)

    def test_ngspice_must_keep_a_tenth_of_each_limit(self):
        known = NOTES + "* KNOWN error 0.2 0.4 #155\n"
        # With UIC, ngspice prints no value at time zero.
        for start in (0, 0.1):
            lines, faults = self.compare(known, [(start, 1.009), (3, 1)], program="ngspice")
            self.assertEqual((len(lines), faults), (1, []))
        self.assertEqual(self.cards, ["V1 a 0 1", ".tran 1 3000m 0 0.1"])
        for samples in ([(0, 1.011), (3, 1)], [(0, 1), (2, 1)]):
            self.assertEqual(len(self.faults(samples=samples, program="ngspice")), 1, samples)

    def test_a_known_stop_does_not_excuse_ngspice(self):
        note = NOTES + "* STOPS error 0.2 after 1 #155\n"
        self.assertEqual(self.faults(note, [(0, 1), (3, 1)], program="ngspice"), [])
        for samples in ([(0, 1.05), (3, 1)], [(0, 1), (2, 1)], []):
            self.assertEqual(len(self.faults(note, samples, program="ngspice",
                                             error=stopped(4, 2))), 1, samples)

    def test_wrong_notes_are_faults(self):
        for notes in ("", NOTES.replace("PROBE", "PROBES"), NOTES.replace("steps 4", "steps 4.5"),
                      NOTES.replace("steps 4", "steps 0"),
                      NOTES.replace("FINE .tran", "FINE"), NOTES.replace("* CHECK error 0.1\n", ""),
                      NOTES.replace("* CHECK steps 4\n", ""), NOTES + "* CHECK error 0.2\n",
                      NOTES.replace("steps 4", "mean 1 of 2"),
                      NOTES + "* CHECK mean 0.1\n", NOTES + "* CHECK other 0.1\n",
                      NOTES + "* PROBE V(b)\n", NOTES + "* FINE .tran 1 3 0 0.1\n",
                      NOTES + "* KNOWN error 0.05 0.2 #1\n", NOTES + "* KNOWN error 0.2 0.3\n",
                      NOTES + "* KNOWN error 0.1 0.2 #1\n", NOTES + "* KNOWN error 0.3 0.2 #1\n",
                      NOTES + "* KNOWN error 0.2 0.3 #1\n* KNOWN error 0.2 0.4 #1\n",
                      NOTES + "* KNOWN mean 0.2 0.3 #1\n", NOTES + "* STOPS step limit #1\n",
                      NOTES + "* STOPS error 0.2 after 1\n", NOTES + "* STOPS error 0.2 #1\n",
                      *(NOTES + f"* STOPS error 0.2 after {least} #1\n"
                        for least in ("x", "nan", "0", "-1", "3", "inf")),
                      NOTES + "* STOPS error x after 1 #1\n",
                      NOTES + "* STOPS error 0.2 after 1 #1\n* STOPS error 0.2 after 1 #1\n",
                      NOTES + "* STOPS error 0.2 after 1 #1\n* KNOWN error 0.2 0.3 #1\n"):
            self.assertIn("a wrong note", "".join(self.faults(notes)), notes)

    def test_each_deck_has_a_reference(self):
        self.assertEqual({path.stem for path in deck_check.TRANSIENT.glob("*.cir")},
                         set(deck_check.REFERENCES))


class Main(unittest.TestCase):
    """Run the whole script on folders with one deck each."""

    def main(self, *options, value=1.0, reference=1.0, decks=True):
        def fake_run(command, text=None, folder=None, limit=None):
            if ".meas" in text:
                return 0, f"name,value\nlevel,{value}\n", ""
            return 0, f"time,V(a)\n0,{value}\n4,{value}\n", ""

        def fake_ngspice(program, circuit, commands, folder):
            Path(folder, "trace.dat").write_text(f"0 {reference}\n3 {reference}\n")
            return f"level = {reference}\n", ""

        with tempfile.TemporaryDirectory() as folder, contextlib.redirect_stdout(io.StringIO()), \
                contextlib.redirect_stderr(io.StringIO()) as self.errors, \
                mock.patch.object(deck_check, "DECKS", Path(folder)), \
                mock.patch.object(deck_check, "TRANSIENT", Path(folder, "transient")), \
                mock.patch.object(deck_check, "REFERENCES",
                                  {"trace": lambda: (lambda time: 1.0, [0, 4])}), \
                mock.patch.object(deck_check, "run", side_effect=fake_run), \
                mock.patch.object(deck_check, "ngspice", side_effect=fake_ngspice), \
                mock.patch.object(shutil, "which", return_value="ngspice"), \
                mock.patch.object(sys, "argv", ["deck_check.py", "--binary", "x", *options]):
            deck_check.TRANSIENT.mkdir()
            if decks:
                Path(folder, "user.cir").write_text(DECK + "* CHECK level 1e-2\n")
                Path(folder, "transient", "trace.cir").write_text(
                    "* title\n.tran 1 4\n.end\n" + NOTES)
            return deck_check.main()

    def test_a_wrong_transient_deck_fails_the_script(self):
        self.assertEqual(self.main("--transient"), 0)
        self.assertEqual(self.main("--transient", value=2.0), 1)
        self.assertIn("FAULT trace error: 1 of 0.1", self.errors.getvalue())

    def test_ngspice_checks_the_references_too(self):
        options = "--ngspice", "ngspice", "--seeds", "0"
        self.assertEqual(self.main(*options), 0)
        # The user deck agrees, but the reference of the transient deck does not.
        self.assertEqual(self.main(*options, value=1.5, reference=1.5), 1)
        self.assertIn("FAULT trace ngspice error", self.errors.getvalue())
        self.assertNotIn("user", self.errors.getvalue())

    def test_a_folder_without_decks_fails_the_script(self):
        self.assertEqual(self.main("--transient", decks=False), 1)
        self.assertIn("no decks", self.errors.getvalue())


class Outcome(unittest.TestCase):
    def test_a_result_needs_a_table(self):
        with mock.patch.object(deck_check, "run", return_value=(0, "a,b\n", "")):
            self.assertRaises(RuntimeError, deck_check.spicecraft, "", "")

    def test_a_damaged_deck_needs_a_result_or_a_message(self):
        for outcome, wrong in [((0, "a\n1\n", ""), False), ((1, "", "an error"), False),
                               ((0, "", "a warning"), True), ((1, "", " "), True),
                               ((0, "a,b\n", ""), True), ((0, "a\nNaN\n", ""), True),
                               ((0, "a\n-inf\n", ""), True), ((1, "a\ninf\n", "an error"), False),
                               ((101, "", "a panic"), True), ((None, "", "no result"), True)]:
            with mock.patch.object(deck_check, "run", return_value=outcome), \
                    concurrent.futures.ThreadPoolExecutor(1) as pool:
                self.assertEqual(bool(deck_check.check_damaged("", pool)), wrong, outcome)

    def test_a_cut_table_is_no_reference(self):
        whole = {"op.dat": "0 1 2\n", "ac.dat": "100 1 0 2 0\n1000 1 0 2 0\n"}
        for changes, usable in [({}, True), ({"op.dat": ""}, False), ({"ac.dat": ""}, False),
                                ({"op.dat": "0 1\n"}, False), ({"ac.dat": "100 1 0 2\n"}, False),
                                ({"ac.dat": "100 1 0 2 9.1e-"}, False), ({"op.dat": "\n"}, False)]:
            def write(_, circuit, commands, folder, limit, files={**whole, **changes}):
                self.assertEqual(limit, deck_check.RANDOM_LIMIT)
                for name, text in files.items():
                    Path(folder, name).write_text(text, encoding="utf-8")

            with mock.patch.object(deck_check, "ngspice", side_effect=write):
                tables = deck_check.random_tables("", "", ["in", "a"])
            self.assertEqual(tables is not None, usable, changes)


if __name__ == "__main__":
    unittest.main()
