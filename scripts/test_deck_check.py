"""Tests of the deck comparison with fixed results of both programs."""

import concurrent.futures
import math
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


class CompareTrace(unittest.TestCase):
    """The reference is 1 V for 4 s."""

    def compare(self, notes=NOTES, samples=((0, 1), (4, 1)), program=None, error=None):
        rows = [["time", "V(a)"], *([str(time), str(value)] for time, value in samples)]

        def fake_ngspice(program, circuit, commands, folder):
            self.cards = circuit.splitlines()
            Path(folder, "trace.dat").write_text(
                "".join(f"{time} {value}\n" for time, value in samples))
            return "", ""

        reference = {"deck": lambda: (lambda time: 1.0, [0, 1, 2, 3, 4])}
        with tempfile.TemporaryDirectory() as folder, \
                mock.patch.object(deck_check, "REFERENCES", reference), \
                mock.patch.object(deck_check, "ngspice", side_effect=fake_ngspice), \
                mock.patch.object(deck_check, "spicecraft", return_value=rows,
                                  side_effect=error and RuntimeError(error)) as self.run_deck:
            path = Path(folder, "deck.cir")
            path.write_text("* title\nV1 a 0 1\n.tran 1 4\n.end\n" + notes, encoding="utf-8")
            return deck_check.compare_trace(path, "", program)

    def faults(self, *arguments, **options):
        return self.compare(*arguments, **options)[1]

    def test_the_error_is_measured_at_samples_and_at_points_of_the_reference(self):
        self.assertEqual(self.faults(), [])
        self.assertEqual(self.faults(samples=[(0, 1), (2.5, 1.09), (4, 1)]), [])
        for samples in ([(0, 1), (2.5, 1.11), (4, 1)], [(0, 0.8), (1, 1), (4, 1)]):
            self.assertEqual(len(self.faults(samples=samples)), 1, samples)
        # The straight line between two exact samples can miss the reference.
        values = deck_check.trace_values([0, 4], [0, 0], {"error": (1, 0)},
                                         lambda time: time * (4 - time), [0, 1, 2, 3, 4])
        self.assertEqual(values, {"error": 4})

    def test_the_error_can_begin_later(self):
        late = NOTES.replace("error 0.1", "error 0.1 from 2")
        self.assertEqual(self.faults(late, [(0, 9), (2, 1), (4, 1)]), [])
        self.assertEqual(len(self.faults(late, [(0, 1), (2, 1.2), (4, 1)])), 1)

    def test_the_step_limit_goes_to_the_program(self):
        self.compare()
        self.assertEqual(self.run_deck.call_args.args[2:],
                         ("--strict", "--tran-probe", "V(a)", "--tran-max-steps", "4"))
        self.assertEqual(self.faults(samples=[(i, 1) for i in range(5)]), [])
        self.assertEqual(len(self.faults(samples=[(i / 2, 1) for i in range(9)])), 1)

    def test_mean_crossing_and_period(self):
        times, values = [0, 1, 2, 3, 4, 5, 6], [-1, 4, -1, 1, -1, 1, 1]
        limits = {"mean": (1, 0.5), "crossing": (1, 0.5), "period": (1, 2)}
        result = deck_check.trace_values(times, values, limits, None, None)
        self.assertAlmostEqual(result["mean"], 4 / 6 - 0.5)
        self.assertAlmostEqual(result["crossing"], 0.2)
        # The upward crossings are at 0.2, 2.5 and 4.5 s.
        self.assertAlmostEqual(result["period"], 0.15)
        del limits["mean"]
        flat = deck_check.trace_values([0, 1], [1, 1], limits, None, None)
        self.assertEqual(flat, {"crossing": math.inf, "period": math.inf})

    def test_a_known_error_must_stay_in_its_range_beyond_the_limit(self):
        note = NOTES + "* KNOWN error 0.2 0.4 #155\n"
        self.assertEqual(self.faults(note, [(0, 1.3), (4, 1)]), [])
        for value in (1, 1.15, 1.5):
            self.assertEqual(len(self.faults(note, [(0, value), (4, 1)])), 1, value)

    def test_a_known_stop_must_stay(self):
        note = NOTES + "* STOPS step limit #155\n"
        lines, faults = self.compare(note, error="reached the 4 step limit")
        self.assertEqual((len(lines), faults), (1, []))
        self.assertEqual(len(self.faults(note, error="a panic")), 1)
        self.assertIn("Remove its STOPS note", self.faults(note)[0])
        self.assertEqual(len(self.faults(error="reached the 4 step limit")), 1)

    def test_a_run_needs_all_its_samples(self):
        for samples in ([(0, 1), (3, 1)], [(0, 1), (2, "nan"), (4, 1)], [(0, 1), (4, "")], [],
                        [(0, 1), (2, 1), (2, 1), (4, 1)]):
            self.assertEqual(len(self.faults(samples=samples)), 1, samples)

    def test_ngspice_must_keep_a_tenth_of_each_limit(self):
        known = NOTES + "* KNOWN error 0.2 0.4 #155\n"
        lines, faults = self.compare(known, [(0, 1.009), (3, 1)], program="ngspice")
        self.assertEqual((len(lines), faults), (1, []))
        self.assertEqual(self.cards, ["V1 a 0 1", ".tran 1 3000m 0 0.1"])
        for samples in ([(0, 1.011), (3, 1)], [(0, 1), (2, 1)]):
            self.assertEqual(len(self.faults(samples=samples, program="ngspice")), 1, samples)

    def test_wrong_notes_are_faults(self):
        for notes in ("", NOTES.replace("PROBE", "PROBES"), NOTES.replace("steps 4", "steps 4.5"),
                      NOTES.replace("FINE .tran", "FINE"), NOTES.replace("* CHECK error 0.1\n", ""),
                      NOTES.replace("* CHECK steps 4\n", ""), NOTES + "* CHECK error 0.2\n",
                      NOTES + "* CHECK mean 0.1\n", NOTES + "* CHECK other 0.1\n",
                      NOTES + "* KNOWN error 0.05 0.2 #1\n", NOTES + "* KNOWN error 0.2 0.3\n",
                      NOTES + "* KNOWN mean 0.2 0.3 #1\n", NOTES + "* STOPS step limit\n",
                      NOTES + "* STOPS a #1\n* KNOWN error 0.2 0.3 #1\n"):
            self.assertIn("a wrong note", "".join(self.faults(notes)), notes)

    def test_each_deck_has_a_reference(self):
        self.assertEqual({path.stem for path in deck_check.TRANSIENT.glob("*.cir")},
                         set(deck_check.REFERENCES))


class Outcome(unittest.TestCase):
    def test_a_result_needs_a_table(self):
        with mock.patch.object(deck_check, "run", return_value=(0, "a,b\n", "")):
            self.assertRaises(RuntimeError, deck_check.spicecraft, "", "")

    def test_a_damaged_deck_needs_a_result_or_a_message(self):
        for outcome, wrong in [((0, "a\n1\n", ""), False), ((1, "", "an error"), False),
                               ((0, "", "a warning"), True), ((1, "", " "), True),
                               ((0, "a,b\n", ""), True), ((0, "a\nNaN\n", ""), True),
                               ((101, "", "a panic"), True), ((None, "", "no result"), True)]:
            with mock.patch.object(deck_check, "run", return_value=outcome), \
                    concurrent.futures.ThreadPoolExecutor(1) as pool:
                self.assertEqual(bool(deck_check.check_damaged("", pool)), wrong, outcome)


if __name__ == "__main__":
    unittest.main()
