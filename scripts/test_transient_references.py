"""Tests of the references for the transient decks."""

import unittest
from math import exp, log, pi, sin, sqrt

import deck_check
import transient_references as references
from transient_references import REFERENCES, integrate, lines, table


def distance(first, second):
    """Return the largest distance between two integrations."""
    (one, times), (other, more) = table(first), table(second)
    return max(abs(one(time) - other(time)) for time in (*times, *more))


class Integration(unittest.TestCase):
    def test_the_step_is_small_enough(self):
        """The error stays below the value in the description of each reference.

        Straight lines join the points, so a step of double size gives four times the error.
        The change is then three times the error."""
        for solve, count, error in (
                (references.loaded_inverter, 300, 0.4e-3),
                (references.diode_recovery, 1000, 1e-3),
                (lambda count: references.converter(False, 10, 1.5e-3, count), 60, 0.3e-3),
                (lambda count: references.converter(True, 50, 1e-3, count), 60, 0.7e-3)):
            fine, coarse, coarser = (solve(count // part) for part in (1, 2, 4))
            change = distance(coarse, fine)
            self.assertLess(change / 3, error)
            self.assertGreater(distance(coarser, coarse), 2.5 * change)

    def test_closed_forms_solve_their_equations(self):
        """Integrate the equations of four decks and compare with the closed forms."""
        source = lines([(0, 0), (1e-9, 10)])
        load = lines([(0, 0), (5e-3, 0), (5e-3 + 1e-9, 1e-3)])
        square = references.pulses(0, 5, 100e-9, 5e-6, 10e-6, 2)
        for deck, rates, start, corners, limit in (
                ("c_sine_filter", lambda time, x: [(10 * sin(2e3 * pi * time) - x[0]) / 1e-4],
                 [0], [i * 50e-6 for i in range(41)], 1e-4),
                ("d_pulse_filter", lambda time, x: [(lines(square)(time) - x[0]) / 1e-6],
                 [0], [time for time, _ in square], 2e-4),
                ("g_load_step_10v", lambda time, x: [(x[1] - load(time)) / 1e-6,
                                                     (source(time) - 10 * x[1] - x[0]) / 1e-3],
                 [0, 0], sorted([1e-9, 5e-3 + 1e-9, *(i * 25e-6 for i in range(221))]), 1e-4),
                ("p_long_tank", lambda time, x: [-(x[1] + x[0] / 1e5) / 1e-6, x[0] / 1e-3],
                 [1, 0], [i * 25e-6 for i in range(41)], 1e-4)):
            exact = REFERENCES[deck]()[0]
            times, states = integrate(rates, start, corners, 50)
            error = max(abs(exact(time) - state[0]) for time, state in zip(times, states))
            self.assertLess(error, limit, deck)


class Points(unittest.TestCase):
    def test_the_points_hide_no_distance(self):
        """Between two points a reference stays near their straight line.

        `trace_values` looks only at samples and at these points. A larger distance between
        them is at most this bend, which must be below 1/20 of each limit. The integrated
        references are straight there. Their bends are part of their stated error."""
        for deck, reference in REFERENCES.items():
            text = (deck_check.TRANSIENT / f"{deck}.cir").read_text(encoding="utf-8")
            _, limits, _, stops, _ = deck_check.trace_notes(text)
            checks = [(limit, begin) for name, (limit, begin) in limits.items() if name == "error"]
            checks += [(limit, 0) for name, limit, _, _ in stops if name == "error"]
            value, points = reference()
            values = list(map(value, points))
            bends = [(t1, max(abs(value(t1 + part * (t2 - t1)) - v1 - part * (v2 - v1))
                              for part in (0.25, 0.5, 0.75)))
                     for t1, t2, v1, v2 in zip(points, points[1:], values, values[1:])]
            for limit, begin in checks:
                self.assertLess(max(bend for time, bend in bends if time >= begin), limit / 20, deck)

    def test_no_sampling_hides_the_fast_ringing(self):
        """Exact samples every 2.8 ns after 60 ns miss deck N by 0.27 V."""
        value, points = REFERENCES["n_fast_ringing"]()
        times = [i * 25e-12 for i in range(2401)] + [60e-9 + i * 2.8e-9 for i in range(1, 100)]
        found = deck_check.trace_values(times, list(map(value, times)), {"error": (0.1, 0)},
                                        value, points)
        self.assertAlmostEqual(found["error"], 0.274, 3)

    def test_small_steps_follow_a_corner(self):
        times = references.grid(1, 2, [0.6], [0.7, 2])
        self.assertEqual([times[0], times[1], times[2], times[-2], times[-1]],
                         [0, 0.5, 0.6, 0.7, 1])
        self.assertAlmostEqual(times[3] - 0.6, 5e-8, 12)
        self.assertEqual(len(times), 205)


class Values(unittest.TestCase):
    def test_the_first_deck_beside_the_rail(self):
        """The first peak of the ringing is 1 + exp(-pi a / w)."""
        value, points = REFERENCES["a_step_beside_rail"]()
        ringing = sqrt(1e9 - 5e3 ** 2)
        self.assertAlmostEqual(max(map(value, points)), 1 + exp(-5e3 * pi / ringing), 5)

    def test_numbers_in_the_decks(self):
        """The inverter is at 2.5 V when the gate is 0.5 ** 0.5 above the threshold."""
        gate = 1 + sqrt(0.5)
        self.assertAlmostEqual(references.inverter(gate), 2.5)
        self.assertAlmostEqual(gate / 5e3 * 1e6, 341.42, 2)
        self.assertAlmostEqual(-200 * log(1 - gate / 5), 83.53, 2)
        self.assertAlmostEqual(2 * pi / sqrt(1e9 - 5 ** 2) * 1e6, 198.69, 2)
        value, _ = REFERENCES["k_pwm_switch"]()
        mean = sum(value((i + 0.5) * 2e-3 / 200000) for i in range(200000)) / 200000
        self.assertAlmostEqual(mean, 2.5025, 3)

    def test_the_inverter_joins_its_two_formulas(self):
        """At the edge of saturation the output is as far above 0 V as the gate above 1 V."""
        edge = (sqrt(101) - 1) / 10
        for gate in (1 + edge - 1e-9, 1 + edge + 1e-9):
            self.assertAlmostEqual(references.inverter(gate), edge, 6)

    def test_a_diode_carries_what_the_switch_does_not(self):
        for current in (-0.5e-9, 0.0, 1e-9, 1e-6, 1e-3, 3.0):
            drop = 0.05 * current + references.THERMAL * log(1 + current / 1e-9)
            for switch in (0.05, 1e6):
                coil = current + (12 + drop) / switch
                self.assertAlmostEqual(references.diode_volts(12, switch, coil), drop, 9)
        # A closed switch leaves the diode without current. All of the 1 A goes to 12 V.
        self.assertAlmostEqual(references.diode_volts(12, 0.05, 1.0), 0.05 - 12, 6)


if __name__ == "__main__":
    unittest.main()
