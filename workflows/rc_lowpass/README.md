# Check an RC low-pass filter from Python

The [client](rc_lowpass.py) runs the existing [low-pass deck](../../spice-core/examples/rc_lowpass.cir),
checks all 21 samples and estimates the half-power cutoff. It uses Python 3.8+
and the standard library. Build a CLI with [selected AC probes](../../ANALYSES.md#selected-ac-columns),
then run these commands from the repository root.

```sh
cargo build --locked --release --bin spicecraft
python3 workflows/rc_lowpass/rc_lowpass.py --workers 1
python3 workflows/rc_lowpass/rc_lowpass.py --workers 4 --svg target/rc-lowpass.svg
```

Use `--binary PATH` for an existing executable. Open the optional SVG in a
browser to compare the simulated samples with the ideal gain and phase curves.
Both worker counts should give the same result.

```text
PASS  21 AC samples from 10 Hz to 1 kHz
Cutoff  159.126 Hz  (ideal 159.155 Hz)
Half power  0.707107 V at -44.994°  (ideal −45°)
100 Hz  0.846733 V at -32.142°
Maximum sample errors  9.94e-10 V and 5.00e-10 rad
```

![Gain and phase of the SPICECraft low-pass filter against ideal RC curves, with a half-power cutoff of 159.13 Hz](response.svg)

The checked-in plot comes from the four-worker command above. Copy
`target/rc-lowpass.svg` to `workflows/rc_lowpass/response.svg` after
reviewing any intended change to the circuit or plot.

## What the client checks

- The CLI receives `--strict --ac-probe 'V(out)' --ac-probe 'VP(out)'`.
  The client waits for a successful exit before using any CSV. A late
  solver failure can leave a valid prefix on stdout. An invalid or incomplete
  sweep exits nonzero without printing a result or replacing an existing plot.
- The CSV must contain frequency in Hz, magnitude in volts and principal
  phase in **radians**, in that order. The expected sweep has 10 samples
  per decade from 10 Hz to 1 kHz, including both endpoints.
- At each frequency the ideal response is `1 / (1 + j 2π f R C)` with
  R = 1 kΩ, C = 1 µF and a 1 V AC input. The last output line reports
  maximum absolute sample errors. Both limits are 2 × 10⁻⁹ in V and rad
  respectively, allowing for the solver's 1 pS node shunts.
- The client interpolates magnitude and phase against log frequency across
  the two samples bracketing 1/√2 V. The estimated cutoff must be within
  0.1% of `1 / (2π R C)` and its phase within 0.05° of −45°. The coarser
  tolerances here account for interpolation between measured points.

Run the injected CSV and failure tests without a built CLI.

```sh
python3 -B -m unittest discover -s workflows/rc_lowpass
```
