"""Tests of the deck comparison with fixed results of both programs."""

import concurrent.futures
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
