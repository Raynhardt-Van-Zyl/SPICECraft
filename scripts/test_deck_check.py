"""Tests of the deck comparison with fixed results of both programs."""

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


if __name__ == "__main__":
    unittest.main()
