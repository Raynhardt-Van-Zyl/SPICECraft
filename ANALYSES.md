# SPICECraft analysis behavior and limits

The kernel is pre-alpha. The checks below exercise specific models and operating ranges.
They do not establish compatibility with every SPICE dialect or process model.

## DC operating point and sweeps

The default DC iteration limit is 200 and the absolute voltage tolerance is 1 µV.
Rust callers can set `newton.max_iterations` and `newton.vntol` on the DC analysis.
Exhausting the iteration budget returns `SpicError::ConvergenceFailed`. Voltage and
current switches select their resistance from the previous bias and must settle before
the solver accepts the operating point. Current switches follow the transient convention
of positive current delivered by the sensing voltage source.

- `.DC source start stop increment` and `AnalysisRequest::DcSweepStep` use a signed
  increment. Decimal suffixes are scaled before conversion to `f64`. Grid arithmetic uses
  the decimal representations of the resulting values. A stop between samples is excluded.
- `AnalysisRequest::DcSweep` takes a point count. It includes both endpoints for two or
  more points. A single point uses the start value.
- These source sweeps support independent voltage and current supplies. They permit up
  to 1,000,000 samples and restore the source on success or error.
- `.TF V(node) source` linearizes at the DC bias. A unit input drive gives the output
  gain in V/V for a voltage source or V/A for a current source. A separate 1 A output
  injection with independent drives suppressed gives the output resistance. Both
  resistances are in ohms. The solver's 1 pS node shunts affect very high impedances.
  Differential output and current-output directives are unsupported.

[DC tests](spice-core/tests/integration_dc_analysis.rs) check the 1 kΩ and 2 kΩ divider,
a current sink's sign, the diode differential resistance, switch feedback and source
restoration. [Grid tests](spice-core/tests/parser_dc_sweep.rs) cover fractional steps,
including a 3 nV step ending exactly at 9 nV.

## Temperature

Use `ParameterSweepKind::Temperature` with finite bounds in °C above absolute zero.
The [example](spice-core/examples/diode_temperature.rs) uses three points. The sweep
restores each element's previous temperature even if a trial fails.

For a diode, let r be the ratio of operating temperature to TNOM in kelvin.
Thermal voltage scales by r. The model scales nominal saturation current by
`r^(XTI/N) × exp(EG × (1 − 1/r) / (N × VTnom))`. Defaults are TNOM = 27 °C,
EG = 1.11 eV, XTI = 3 and VT = 25.85 mV at 27 °C. N and RS stay fixed. VJ is a
junction potential and does not override VT. Temperature sweeps reject built-in
transistor models without temperature support. Passive component values remain fixed.

[Temperature tests](spice-core/tests/integration_temperature.rs) compare a current-driven
diode to the inverse Shockley equation within 2 µV, including series resistance and
non-default model coefficients.

## AC and noise

AC requests use a **total** point count, including for logarithmic spacing. Use 1 to
1,000,000 points and increasing finite bounds. Linear sweeps may start at zero.
Decade and octave sweeps require positive frequencies. AC returns all samples or an
error. Real and complex matrix solutions undergo scaled per-equation residual checks
with a relative tolerance of 1e−8. Nonlinear devices require a successful DC bias.
The basic MOSFET gain model uses gm and gds and omits body transconductance and
parasitic capacitances. See the [AC tests](spice-core/tests/integration_ac_verification.rs).

`AnalysisRequest::Noise` measures voltage noise between the output and reference nodes.
For each frequency a transposed AC solve gives the transfer from each noise source
to that voltage. The contributions and total spectral density are in V/√Hz.
`analysis::noise::total_integrated_noise` integrates power by the trapezoidal rule
and returns volts RMS. Ideal independent sources generate no noise.

The white-noise approximation uses 300 K resistor thermal noise, diode shot and series
resistance noise, independent BJT base and collector shot noise, and the long-channel
MOSFET saturation approximation with γ = 2/3. It omits flicker noise and correlations.
JFET, BSIM3, VDMOS, switches and lossy lines return an unsupported-model error.
[Noise tests](spice-core/tests/integration_noise.rs) check RC filtering, differential
measurements, a controlled-source amplifier and a biased diode.

## Transient and spectral analyses

A transient run must reach its requested stop time. It allows 100,000 accepted steps
after the initial sample and up to 32 retries per step. A failed solve must make a
strictly smaller retry possible. The integration-method selector does not yet change
the device equations. The [RC test](spice-core/tests/integration_transient_reliability.rs)
checks a 1 ms time constant at a requested 1 µs step.

Use `FourierAnalysis::try_run` or `try_run_with_signal` for checked results.
The legacy methods return a default result on invalid input. Fourier analysis uses the
latest complete cycles, interpolating adaptive samples onto a uniform grid. Phase is
relative to the first retained sample. Only harmonics below Nyquist are reported.
A rectangular window is used when the requested window would mix adjacent harmonic
bins. Sampling density still limits accuracy.

`dc_component` is signed. `total_rms` covers the reported AC harmonics and
`signal_rms` includes DC. THD is the root sum of squared higher harmonic amplitudes
divided by the fundamental amplitude. The [tests](spice-core/tests/integration_fourier.rs)
include a pure sine and a three-tone signal with 50% THD. The separate
`DistortionAnalysis` still estimates device harmonics heuristically.

## Parser and Rust API notes

- Explicit DC and AC drives can coexist with SIN, PULSE or PWL waveforms. An explicit
  DC value takes precedence over the waveform's implicit bias. Malformed independent
  sources now propagate errors through top-level and subcircuit assembly.
- The explicit source fallback preserves typed validation errors. Use typed assembly
  directly for native decks. The legacy fallback supports only a subset of syntax.
- Behavioral expressions allow 64 tree levels including leaves, 64 nested syntax levels
  and 4,096 nodes. Call `Expr::check_limits` for constructed expressions. Cloning and
  destruction are iterative. Match on `&expr` when binding owned fields because `Expr`
  implements `Drop`.
- Construct diodes with `Diode::new` or `Diode::with_params`. Update exhaustive matches
  for `AnalysisRequest::DcSweepStep` and the new `TransferFunction` variants of
  `AnalysisDirective` and `AnalysisSpec`. Source and temperature sweep voltage rows
  contain only non-ground node voltages, in node order.
