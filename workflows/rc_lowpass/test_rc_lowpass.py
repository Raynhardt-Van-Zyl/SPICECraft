"""Check the client independently of an installed SPICECraft binary."""

import io
import math
import os
import subprocess
import sys
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import patch
from xml.etree import ElementTree

import rc_lowpass as rc


def exact_rows():
    rows = ["Frequency (Hz),V(out) (V),VP(out) (rad)"]
    for i in range(21):
        hz = 10 * 10 ** (i / 10)
        x = 2 * math.pi * hz * 0.001
        rows.append(f"{hz},{1 / math.hypot(1, x)},{-math.atan(x)}")
    return rows


def response(rows, status=0, stderr=""):
    process = subprocess.CompletedProcess([], status, "\n".join(rows), stderr)
    return patch("rc_lowpass.subprocess.run", return_value=process)


class LowPassClient(unittest.TestCase):
    def test_redirected_output_has_every_character(self):
        # cp1252, the usual encoding on Windows, has no minus sign U+2212.
        script = """
import runpy, test_rc_lowpass as test
with test.response(test.exact_rows()):
    runpy.run_path("rc_lowpass.py", run_name="__main__")
"""
        result = subprocess.run(
            [sys.executable, "-B", "-c", script], cwd=Path(__file__).parent, capture_output=True,
            env={**os.environ, "PYTHONIOENCODING": "cp1252"},
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("(ideal \u221245°)", result.stdout.decode("utf-8"))

    def test_log_interpolation_and_plot(self):
        with response(exact_rows()):
            samples = rc.simulate("spicecraft", 1)
        cutoff = rc.half_power(samples)
        self.assertAlmostEqual(cutoff.hz, 159.126, places=3)
        self.assertAlmostEqual(math.degrees(cutoff.radians), -44.994, places=3)
        plot = ElementTree.fromstring(rc.bode_svg(samples, cutoff))
        self.assertIn("159.13 Hz", "".join(plot.itertext()))
        self.assertEqual(len(plot.findall("{*}polyline")), 2)

    def test_invalid_probe_data(self):
        header, first, *rest = exact_rows()
        for bad in [
            [header.replace("rad", "deg"), first, *rest],
            [header, "10,1", *rest],
            [header, "10,NaN,-0.063", *rest],
            [header, "10,0.5,-0.063", *rest],
            [header, first.replace(",-", ","), *rest],
            [header, first, first, *rest[1:]],
            [header, first, *rest[:-1]],
            [header, first, *rest, rest[-1]],
        ]:
            with self.subTest(first=bad[:2], length=len(bad)), response(bad):
                with self.assertRaises(ValueError):
                    rc.simulate("spicecraft", 4)

    def test_late_failure_discards_stdout_and_preserves_previous_plot(self):
        out, err = io.StringIO(), io.StringIO()
        with TemporaryDirectory() as directory:
            path = Path(directory) / "previous.svg"
            path.write_text("unchanged")
            with response(exact_rows()[:-1], 1, "late solve failed"), redirect_stdout(out), redirect_stderr(err):
                with self.assertRaises(SystemExit) as failure:
                    rc.main(["--svg", str(path)])
            self.assertEqual(failure.exception.code, 1)
            self.assertIn("late solve failed", err.getvalue())
            self.assertEqual(out.getvalue(), "")
            self.assertEqual(path.read_text(), "unchanged")


if __name__ == "__main__":
    unittest.main()
