"""Run with python3 -B -m unittest discover -s benchmarks -p test_ac_compare.py."""

from contextlib import redirect_stderr, redirect_stdout
import io
from itertools import count
import math
import subprocess
import sys
import unittest
from unittest.mock import patch

import ac_compare
import diode_ac
import fet_ac


HEADER = ["Frequency (Hz)", "out_mag (V)", "out_phase (deg)", "IR(V1) (A)", "IP(V1) (rad)"]
EXPECTED = [(10, [1., math.pi, -1e-4, -math.pi])]
BASE = (",".join(HEADER) + "\n10,1,180,-1e-4,-3.141592653589793\n").encode()
CANDIDATE = BASE.replace(b"10,1,180", b"1e1,1.000000001,-179.9999999").replace(
    b"-1e-4,-3.141592653589793", b"-0.0001000001,3.14159265"
)


def run_pair(before, after, *, phasors=True, drift=None):
    """One case, two worker counts, one warmup and one timed pair per worker count."""
    def verify(data, _count, _probes, baseline=None):
        ac_compare.verify_csv(data, HEADER, EXPECTED, baseline)

    calls = count()

    def simulate(command, **kwargs):
        raw = before if command[0].name == "before" else after
        if next(calls) == drift:
            raw = raw.replace(b"-1e-4", b"-1.0e-4").replace(b"1e1,", b"10,")
        return subprocess.CompletedProcess(command, 0, raw, b"")

    args = ["test", "--baseline", "before", "--candidate", "after", "--pairs", "1"]
    if phasors:
        args.append("--compare-phasors")
    out, err = io.StringIO(), io.StringIO()
    with patch.object(sys, "argv", args), patch.object(subprocess, "run", simulate):
        with redirect_stdout(out), redirect_stderr(err):
            try:
                ac_compare.compare("test", "Loads", [1], int, 1, bytes, [("IR(V1)", "A")], verify)
            except SystemExit as exc:
                if exc.code != 1 or out.getvalue():
                    raise
    return out.getvalue(), err.getvalue()


class CheckedVariants(unittest.TestCase):
    def test_default_is_exact_and_phasors_can_cross_the_phase_cut(self):
        out, err = run_pair(BASE, BASE, phasors=False)
        self.assertTrue(out.startswith("1 points, 1 timed pair"))
        self.assertEqual(err, "")
        self.assertIn("differs from baseline", run_pair(BASE, CANDIDATE, phasors=False)[1])
        out, err = run_pair(BASE, CANDIDATE)
        self.assertIn("Compared phasors", out)
        self.assertIn("Speedup", out)
        self.assertEqual(err, "")

    def test_every_repeat_must_be_byte_exact(self):
        # Worker 4 probe and node repetitions, then both builds in warmups
        # and timed pairs. Only the initial worker 1 runs can set references.
        for index in (2, 3, 6, 7, *range(8, 16)):
            with self.subTest(call=index):
                self.assertIn("differs from baseline", run_pair(BASE, CANDIDATE, drift=index)[1])

    def test_both_circuit_checks_and_direct_comparison_are_required(self):
        low = BASE.replace(b",1,", b",0.999999992,")
        high = BASE.replace(b",1,", b",1.000000008,")
        wrong = BASE.replace(b",1,", b",1.000000012,")
        # Within each other's tolerance, but one misses the circuit target.
        self.assertIn("from circuit", run_pair(high, wrong)[1])
        self.assertIn("from circuit", run_pair(wrong, high)[1])
        # Both independently acceptable, but too far apart from one another.
        self.assertIn("from baseline", run_pair(low, high)[1])

    def test_malformed_grid_nonfinite_or_corrupted_fields(self):
        for old, new in [
            (b"(deg)", b"(rad)"), (b"10,", b"10.000000001,"), (b"180", b"nan"),
            (b"180", b"-179.99"), (b"-1e-4", b"1e-4"), (b"-1e-4", b"inf"),
            (b",-1e-4", b""), (b"-3.14159", b"-3.04159"), (b"\n10,", b"\n\n10,"),
        ]:
            with self.subTest(new=new):
                self.assertTrue(run_pair(BASE, BASE.replace(old, new))[1])
        self.assertIn("extra CSV", run_pair(BASE, BASE + b"10,1,180,-1e-4,-3.14\n")[1])

    def test_signed_supply_probes_against_both_electrical_models(self):
        # DC row from a two-device AC sweep in each bank.
        for model, dc in [
            (diode_ac, "-1.227563345e-3,-7.087340275e-4,-2.617993878,0.523598776"),
            (fet_ac, "-9.412696327e-4,-2.48011314e-5,-8.66e-13,-5e-13,-3.54e-13,3.54e-13"),
        ]:
            with self.subTest(model=model.__name__), patch.object(model, "POINTS", 1):
                labels = ",".join(f"{name} ({unit})" for name, unit in model.PROBES)
                data = f"Frequency (Hz),{labels}\n0,{dc}\n".encode()
                model.verify(data, 2, model.PROBES)
                with self.assertRaisesRegex(ValueError, "from circuit"):
                    model.verify(data.replace(b"0,-", b"0,", 1), 2, model.PROBES, baseline=data)


if __name__ == "__main__":
    unittest.main()
