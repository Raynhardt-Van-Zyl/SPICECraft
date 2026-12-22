"""Run the divider checks without installing a SPICECraft binary."""

from contextlib import redirect_stderr, redirect_stdout
import io
import subprocess
import unittest
from unittest.mock import patch

import divider_yield as study


HEADER = "Trial,Seed,Tolerance,V(out) (V),Upper limit (V),Pass\n"
SAMPLES = (
    HEADER
    + "0,42,5e-2,5.1520497200259125e0,5.1e0,0\n"
    + "1,42,5e-2,5.127373174334518e0,5.1e0,0\n"
    + "2,42,5e-2,4.7480518427834655e0,5.1e0,1\n"
)


class DividerYield(unittest.TestCase):
    def test_checked_summary_and_worker_option(self):
        process = subprocess.CompletedProcess([], 0, SAMPLES, "")
        out = io.StringIO()
        with patch.object(subprocess, "run", return_value=process) as run, redirect_stdout(out):
            study.main(["--runs", "3", "--workers", "4"])
        self.assertIn("33.33%  (1/3 at or below 5.1 V)", out.getvalue())
        self.assertIn("4.748052 to 5.152050 V", out.getvalue())
        command = run.call_args.args[0]
        self.assertEqual(command[1:6], ["--strict", "--workers", "4", "--monte-carlo", "out"])
        self.assertEqual(command[-1], study.DECK)

    def test_inclusive_limit_and_ground_shunt(self):
        nominal = HEADER + "0,42,0,4.9999999975,4.9999999975,1\n"
        self.assertEqual(study.check_csv(nominal, 1, 42, 0, 4.9999999975)[0], 1)
        with self.assertRaisesRegex(ValueError, "expected"):
            study.check_csv(nominal.replace("4.9999999975", "5", 1), 1, 42, 0, 4.9999999975)

    def test_signed_output_and_full_seed_precision(self):
        reverse = HEADER + "0,3,2,-2.4377723825465765,-2,1\n"
        self.assertEqual(study.check_csv(reverse, 1, 3, 2, -2)[0], 1)
        seed = (1 << 64) - 1
        full = HEADER + f"0,{seed},0.05,5.018048054094005,5.1,1\n"
        self.assertEqual(study.check_csv(full, 1, seed, .05, 5.1)[0], 1)
        with self.assertRaisesRegex(ValueError, "seed"):
            study.check_csv(full, 1, seed - 1, .05, 5.1)

    def test_corrupt_metadata_samples_and_counts(self):
        for old, new in [
            ("V(out)", "V(in)"), ("1,42,", "0,42,"), ("5e-2", ".01"),
            ("5.1e0", "5.2"), ("4.7480518427834655e0", "NaN"),
            ("4.7480518427834655e0", "4.7"), (",1\n", ",0\n"),
            (",1\n", "\n"), (",1\n", ",1\nextra\n"),
        ]:
            with self.subTest(old=old, new=new), self.assertRaises(ValueError):
                study.check_csv(SAMPLES.replace(old, new, 1), 3, 42, .05, 5.1)
        with self.assertRaisesRegex(ValueError, "missing"):
            study.check_csv(SAMPLES, 4, 42, .05, 5.1)

    def test_late_failure_suppresses_summary(self):
        process = subprocess.CompletedProcess([], 1, SAMPLES, "solver failed")
        out, err = io.StringIO(), io.StringIO()
        with patch.object(subprocess, "run", return_value=process), redirect_stdout(out), redirect_stderr(err):
            with self.assertRaises(SystemExit) as failure:
                study.main(["--runs", "3"])
        self.assertEqual(failure.exception.code, 1)
        self.assertEqual(out.getvalue(), "")
        self.assertIn("solver failed", err.getvalue())


if __name__ == "__main__":
    unittest.main()
