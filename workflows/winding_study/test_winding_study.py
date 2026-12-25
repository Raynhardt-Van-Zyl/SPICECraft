"""Exercise the winding study without a simulator."""

from contextlib import redirect_stderr, redirect_stdout
import csv
import io
import subprocess
import unittest
from unittest.mock import patch

import winding_study as study

# Three samples from the coarse run with counters for this reduced trace.
TRACE = """Time (s),V(p) (V),V(s) (V),I(L1) (A),I(L2) (A)
0e0,9.99999999e-1,0e0,0e0,0e0
2e-11,9.166616656193582e-1,8.332833298118203e-2,8.33383334638871e-5,-8.33283330638811e-5
2e-8,4.950246682328725e-1,4.9502466683156854e-1,5.049753312721396e-4,-4.950246673266336e-4
"""
STATS = (
    "transient attempted=12 accepted=2 rejected=10 startup_rejections=10 "
    "estimate_solves=20 unavailable_estimates=0 startup_at_minimum=true "
    "corner_solves=0\n"
    "estimate integration_ratio=0 integration_time=none integration_at=none "
    "line_ratio=0 line_time=none line_at=none steps_above_limit=0 "
    "steps_checked=2\n"
)


class WindingStudy(unittest.TestCase):
    def test_peak_is_interior_and_floor_is_reported(self):
        row = study.summarize(TRACE, STATS, .9999, 20000)
        self.assertTrue(row["startup_at_minimum"])
        self.assertFalse(row["target_met"])
        self.assertAlmostEqual(row["first_ps"], 20)
        self.assertAlmostEqual(row["first_i2_uA"], -83.32833, places=5)
        for key in ("peak_vp_uV", "peak_vs_uV", "peak_i1_nA", "peak_i2_nA"):
            self.assertAlmostEqual(row[key], 7301.290, places=3)

    def test_invalid_probe_data(self):
        for before, after in [
            ("I(L1)", "I(L3)"), ("0e0,", "1e-13,"), ("2e-11,", "0,"),
            ("9.166616656193582e-1", "nan"), ("-8.332", "8.332"),
            ("2e-8,", "1e-8,"), (",0e0\n", "\n"),
        ]:
            with self.subTest(before=before), self.assertRaises(ValueError):
                study.summarize(TRACE.replace(before, after, 1), STATS, .9999, 20000)
        # Reversing both secondary probes still satisfies KCL but violates the mode solution.
        with self.assertRaisesRegex(ValueError, "1%"):
            study.summarize(TRACE, STATS, -.9999, 20000)

    def test_malformed_counts_or_wrong_sample_count(self):
        for bad in [
            "", STATS * 2, STATS.replace("estimate ", ""), STATS.splitlines()[0],
            STATS.replace("true", "1"), STATS.replace("12", "11"),
            STATS.replace("20", "18"), STATS.replace("estimates=0", "estimates=1"),
            STATS.replace("12", "13").replace("accepted=2", "accepted=3"),
        ]:
            with self.subTest(stderr=bad), self.assertRaises(ValueError):
                study.summarize(TRACE, bad, .9999, 20000)

    @patch.object(study, "STUDY", ((.9999, (.125,)),))
    def test_reverse_summary_and_caution(self):
        trace = TRACE.splitlines()[0] + "\n"
        for t in (0, 1.25e-13, 20e-9):
            trace += ",".join(map(str, (t, *study.reference(t, -.9999)))) + "\n"
        process = subprocess.CompletedProcess([], 0, trace, STATS)
        out, err = io.StringIO(), io.StringIO()
        with patch.object(subprocess, "run", return_value=process) as run:
            with redirect_stdout(out), redirect_stderr(err):
                study.main(["--csv", "--reverse"])
        self.assertIn("coupling=-0.9999 step=0.125p", run.call_args.kwargs["input"])
        self.assertIn("--tran-stats", run.call_args.args[0])
        self.assertEqual(run.call_args.args[0].count("--tran-probe"), 4)
        row, = csv.DictReader(io.StringIO(out.getvalue()))
        self.assertGreater(float(row["first_i2_uA"]), 0)
        self.assertEqual(row["target_met"], "True")
        self.assertIn("Caution", err.getvalue())

    @patch.object(study, "FLOORS", ((.9999, (.1,)),))
    def test_floor_sweep_uses_longer_window_and_keeps_requested_step(self):
        trace = TRACE.splitlines()[0] + "\n"
        for t in (0, 1.526e-13, 2e-6):
            trace += ",".join(map(str, (t, *study.reference(t, .9999)))) + "\n"
        process = subprocess.CompletedProcess([], 0, trace, STATS.replace("true", "false"))
        out, err = io.StringIO(), io.StringIO()
        with patch.object(subprocess, "run", return_value=process) as run:
            with redirect_stdout(out), redirect_stderr(err):
                study.main(["--sweep-minimum", "--csv"])
        cmd = run.call_args.args[0]
        self.assertEqual(float(cmd[cmd.index("--tran-min-step") + 1]), 1e-13)
        deck = run.call_args.kwargs["input"]
        self.assertIn("step=20000p", deck)
        self.assertIn(".tran {step} 2u UIC", deck)
        row, = csv.DictReader(io.StringIO(out.getvalue()))
        self.assertEqual(row["tstep_ps"], "20000")
        self.assertEqual(row["minimum_ps"], "0.1")
        self.assertEqual(err.getvalue(), "")

    def test_failure_or_unconverged_grid_suppresses_summary(self):
        for code, message in [(1, "exited 1"), (0, "fine trace exceeds")]:
            process = subprocess.CompletedProcess([], code, TRACE, STATS)
            out, err = io.StringIO(), io.StringIO()
            with patch.object(subprocess, "run", return_value=process):
                with redirect_stdout(out), redirect_stderr(err), self.assertRaises(SystemExit):
                    study.main([])
            self.assertEqual(out.getvalue(), "")
            self.assertIn(message, err.getvalue())


if __name__ == "__main__":
    unittest.main()
