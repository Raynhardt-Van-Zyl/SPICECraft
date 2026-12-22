# Transient convergence with adaptive steps

**A coarse first interval can dominate the whole trace.** In the underdamped
RLC step response below, tightening `reltol` from `1e-3` to `1e-4` raised
the trapezoidal step count from 3,398 to 10,012. Both errors at exactly
12 µs rounded to 103.5 mV. Starting at 1 ns instead of 1 µs with
`reltol=1e-3` reduced that error to 0.8075 µV in 6,619 steps.

Run this [opt-in study](../spice-core/tests/transient_convergence.rs) from
the repository root. It prints the table below and requires no external simulator.

```sh
cargo test --locked -q -p spice-core --test transient_convergence -- --ignored --nocapture --test-threads=1
```

The measurements used the solver at `206970ba` with Rust 1.100.1 on Linux
x86-64. Two runs agreed at the displayed precision. The test checks ordered,
finite output samples and complete grid coverage. The measured errors are observations
so future solver changes can improve them.

## Measurement

- Every run uses `TransientStartup::UseInitialConditions` with zero initial
  charge and flux, a 12 µs stop, no explicit `TMAX` and a 1 µs requested
  first interval. The extra RLC runs request 1 ns. All runs set controller
  bounds of 1 ns and 100 µs independently of the initial request. The
  absolute tolerance is `1e-6`, shrink factor 0.5 and growth factor 1.5.
- `visit_window` starts at zero. **Steps** counts positive-time callbacks,
  excluding the initial solve. The visitor exposes accepted states only.
  No rejected-trial or Newton-iteration counts are inferred.
- All errors are absolute differences in `V(out)` from a closed-form
  solution. **First** gives the actual first interval. **First error** and
  **Final error** use solver samples directly. The first sample time can
  vary by run. The final time is always exactly 12 µs.
- **Worst error** is the maximum on a common grid every 10 ns from 10 ns
  through 12 µs, using straight-line interpolation between accepted samples.
  It can miss peaks between grid points. **Interp** repeats that calculation
  with exact values at the accepted times. It isolates the effect of linear
  interpolation on a perfect trace over the same intervals. The maxima can
  occur at different times, so subtracting them would misstate solver error.

## Circuits and reference solutions

The 1 V DC source and zero initial conditions give the step responses.
The reference includes a shunt `g = 1e-12 S` at each non-ground node.

- **Rc** connects a 1 kΩ series resistor to a grounded 1 nF capacitor.
  With `Y = 1/R + g`, its voltage is `(1 − exp(−tY/C)) / (RY)`.
- **Rl** connects a 1 mH series inductor to a grounded 1 kΩ load.
  The resistor voltage is `1 − exp(−t/(LY))`.
- **Ring** and **Resonance** use this series RLC. For Resonance replace
  the DC drive by `Vin in 0 SIN(0 1 159154.94309189534)`. This drives the
  nominal series resonance `ω = 1/√(LC) = 10⁶ rad/s` at a quality factor of 5.

```spice
* Ring
Vin in 0 1
R1 in mid 200
L1 mid out 1m
C1 out 0 1n
.TRAN 1u 12u UIC
.END
```

The shunted feed has voltage gain `k = 1/(1 + Rg)` and resistance
`r = kR`. Let `b = 1 + rg`, `a = (r/L + g/C)/2` and
`d = √(b/(LC) − a²)`. The forced solution `f(t)` is `k/b` for Ring.
For Resonance it is `Im(H exp(jωt))`, where
`H = k / (b − LCω² + jω(rC + Lg))`. The homogeneous term enforces zero
initial voltage and slope, giving

```text
V(out) = f(t) − exp(−at) [ f(0) cos(dt) + (f′(0) + a f(0)) sin(dt) / d ]
```

As an independent check, ngspice 44.2 matched both RLC references at 1 and
12 µs within 38 nV. The separate runs used `.options reltol=1e-7 abstol=1e-14
vntol=1e-10`, `tran 1u 12u 0 0.2n UIC` and `linearize v(out)`.

## Limits observed

- For both first-order loads the adaptive UIC limit shortens the initial
  interval. Backward Euler reaches the 1 ns floor by `reltol=1e-3`. Another
  tenfold reduction leaves the step count and worst error unchanged.
- The single-storage limit skips RLC networks. All three methods start
  with backward Euler. For Ring the first 1 µs step gives 0.454545 V
  against 0.431028 V analytically. The controller adjusts subsequent
  intervals from the change in node voltages. It accepts that first step
  and propagates its state. This explains why even the exact endpoint
  can have substantial error after thousands of steps.
- At resonance the sine source also limits the initial interval. The worst
  error falls for all methods as `reltol` decreases. Backward Euler's
  **final** error still rises from 5.388 mV to 6.151 mV between `1e-3` and
  `1e-4`. A single endpoint is a poor proxy for accuracy over an oscillation.

## Results

| Circuit | Method | reltol | Request (ns) | Steps | First (ns) | First error (V) | Worst error (V) | Interp (V) | Final error (V) |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Rc | BackwardEuler | 1e-2 | 1000 | 934 | 10.000 | 4.918e-5 | 1.832e-3 | 1.121e-6 | 4.404e-6 |
| Rc | BackwardEuler | 1e-3 | 1000 | 12000 | 1.000 | 4.992e-7 | 1.839e-4 | 2.220e-16 | 3.695e-8 |
| Rc | BackwardEuler | 1e-4 | 1000 | 12000 | 1.000 | 4.992e-7 | 1.839e-4 | 2.220e-16 | 3.695e-8 |
| Rc | Trapezoidal | 1e-2 | 1000 | 331 | 10.000 | 4.918e-5 | 4.918e-5 | 1.990e-5 | 5.619e-7 |
| Rc | Trapezoidal | 1e-3 | 1000 | 2994 | 1.000 | 4.992e-7 | 5.104e-7 | 6.555e-7 | 3.710e-9 |
| Rc | Trapezoidal | 1e-4 | 1000 | 5541 | 1.000 | 4.992e-7 | 4.940e-7 | 2.265e-8 | 3.123e-10 |
| Rc | Gear | 1e-2 | 1000 | 331 | 10.000 | 4.918e-5 | 7.032e-5 | 1.990e-5 | 2.442e-6 |
| Rc | Gear | 1e-3 | 1000 | 2994 | 1.000 | 4.992e-7 | 1.059e-6 | 6.555e-7 | 1.515e-8 |
| Rc | Gear | 1e-4 | 1000 | 5541 | 1.000 | 4.992e-7 | 7.397e-7 | 2.265e-8 | 1.265e-9 |
| Rl | BackwardEuler | 1e-2 | 1000 | 934 | 10.000 | 4.918e-5 | 1.832e-3 | 1.121e-6 | 4.404e-6 |
| Rl | BackwardEuler | 1e-3 | 1000 | 12000 | 1.000 | 4.992e-7 | 1.839e-4 | 1.841e-13 | 3.695e-8 |
| Rl | BackwardEuler | 1e-4 | 1000 | 12000 | 1.000 | 4.992e-7 | 1.839e-4 | 1.110e-16 | 3.695e-8 |
| Rl | Trapezoidal | 1e-2 | 1000 | 331 | 10.000 | 4.918e-5 | 4.918e-5 | 1.990e-5 | 5.619e-7 |
| Rl | Trapezoidal | 1e-3 | 1000 | 2994 | 1.000 | 4.992e-7 | 5.104e-7 | 6.555e-7 | 3.710e-9 |
| Rl | Trapezoidal | 1e-4 | 1000 | 5541 | 1.000 | 4.992e-7 | 4.940e-7 | 2.265e-8 | 3.123e-10 |
| Rl | Gear | 1e-2 | 1000 | 331 | 10.000 | 4.918e-5 | 7.032e-5 | 1.990e-5 | 2.442e-6 |
| Rl | Gear | 1e-3 | 1000 | 2994 | 1.000 | 4.992e-7 | 1.059e-6 | 6.555e-7 | 1.515e-8 |
| Rl | Gear | 1e-4 | 1000 | 5541 | 1.000 | 4.992e-7 | 7.397e-7 | 2.265e-8 | 1.265e-9 |
| Ring | BackwardEuler | 1e-2 | 1000 | 365 | 1000.000 | 2.352e-2 | 3.384e-1 | 9.746e-2 | 1.489e-1 |
| Ring | BackwardEuler | 1e-3 | 1000 | 3393 | 1000.000 | 2.352e-2 | 3.366e-1 | 9.746e-2 | 1.313e-1 |
| Ring | BackwardEuler | 1e-4 | 1000 | 10012 | 1000.000 | 2.352e-2 | 3.365e-1 | 9.746e-2 | 1.300e-1 |
| Ring | BackwardEuler | 1e-3 | 1 | 6618 | 1.000 | 4.998e-7 | 3.400e-3 | 5.348e-7 | 3.399e-3 |
| Ring | Trapezoidal | 1e-2 | 1000 | 428 | 1000.000 | 2.352e-2 | 2.668e-1 | 9.746e-2 | 1.036e-1 |
| Ring | Trapezoidal | 1e-3 | 1000 | 3398 | 1000.000 | 2.352e-2 | 2.668e-1 | 9.746e-2 | 1.035e-1 |
| Ring | Trapezoidal | 1e-4 | 1000 | 10012 | 1000.000 | 2.352e-2 | 2.668e-1 | 9.746e-2 | 1.035e-1 |
| Ring | Trapezoidal | 1e-3 | 1 | 6619 | 1.000 | 4.998e-7 | 1.586e-6 | 5.397e-7 | 8.075e-7 |
| Ring | Gear | 1e-2 | 1000 | 407 | 1000.000 | 2.352e-2 | 2.973e-1 | 9.746e-2 | 1.155e-1 |
| Ring | Gear | 1e-3 | 1000 | 3393 | 1000.000 | 2.352e-2 | 2.973e-1 | 9.746e-2 | 1.150e-1 |
| Ring | Gear | 1e-4 | 1000 | 10012 | 1000.000 | 2.352e-2 | 2.973e-1 | 9.746e-2 | 1.150e-1 |
| Ring | Gear | 1e-3 | 1 | 6619 | 1.000 | 4.998e-7 | 5.934e-6 | 5.397e-7 | 2.914e-6 |
| Resonance | BackwardEuler | 1e-2 | 1000 | 3511 | 282.843 | 1.596e-2 | 4.354e-2 | 1.411e-3 | 1.218e-2 |
| Resonance | BackwardEuler | 1e-3 | 1000 | 11830 | 89.443 | 5.779e-4 | 7.446e-3 | 4.554e-5 | 5.388e-3 |
| Resonance | BackwardEuler | 1e-4 | 1000 | 11951 | 28.284 | 1.871e-5 | 6.626e-3 | 1.331e-6 | 6.151e-3 |
| Resonance | BackwardEuler | 1e-3 | 1 | 12000 | 1.000 | 8.331e-10 | 6.561e-3 | 7.550e-15 | 6.238e-3 |
| Resonance | Trapezoidal | 1e-2 | 1000 | 3514 | 282.843 | 1.596e-2 | 3.248e-2 | 1.411e-3 | 4.788e-3 |
| Resonance | Trapezoidal | 1e-3 | 1000 | 11830 | 89.443 | 5.779e-4 | 3.429e-3 | 4.554e-5 | 6.402e-4 |
| Resonance | Trapezoidal | 1e-4 | 1000 | 11951 | 28.284 | 1.871e-5 | 3.448e-4 | 1.331e-6 | 6.778e-5 |
| Resonance | Trapezoidal | 1e-3 | 1 | 12000 | 1.000 | 8.331e-10 | 1.250e-6 | 7.550e-15 | 1.039e-6 |
| Resonance | Gear | 1e-2 | 1000 | 3515 | 282.843 | 1.596e-2 | 3.681e-2 | 1.411e-3 | 5.581e-3 |
| Resonance | Gear | 1e-3 | 1000 | 11830 | 89.443 | 5.779e-4 | 3.915e-3 | 4.554e-5 | 7.351e-4 |
| Resonance | Gear | 1e-4 | 1000 | 11951 | 28.284 | 1.871e-5 | 3.939e-4 | 1.331e-6 | 7.446e-5 |
| Resonance | Gear | 1e-3 | 1 | 12000 | 1.000 | 8.331e-10 | 5.370e-6 | 7.550e-15 | 4.381e-6 |

## Resonance with a shorter sine startup interval

The solver at `8ce57a22` adds a [first-step limit](../spice-core/tests/integration_sine_startup.rs)
for adaptive runs with an undamped sine already active at zero. With
`reltol=1e-3` and a 1 µs request, the first interval fell from 89.443 ns
to 1 ns. The trapezoidal worst error fell from 3.429 mV to 1.250 µV in
12,000 accepted steps, up from 11,830. Gear's worst error fell from
3.915 mV to 5.370 µV.

Backward Euler's worst error fell from 7.446 mV to 6.561 mV, but its
endpoint error rose from 5.388 mV to 6.238 mV. It remains first order
throughout the run. At `reltol=1e-4`, the first interval is 0.1 ns while
the controller retains its 1 ns minimum for regular steps. Samples shift
off the comparison grid, and the trapezoidal worst error rises slightly
to 1.462 µV.

| Circuit | Method | reltol | Request (ns) | Steps | First (ns) | First error (V) | Worst error (V) | Interp (V) | Final error (V) |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Resonance | BackwardEuler | 1e-2 | 1000 | 3272 | 10.000 | 8.313e-7 | 2.619e-2 | 4.780e-6 | 2.050e-2 |
| Resonance | BackwardEuler | 1e-3 | 1000 | 12000 | 1.000 | 8.331e-10 | 6.561e-3 | 7.550e-15 | 6.238e-3 |
| Resonance | BackwardEuler | 1e-4 | 1000 | 12001 | 0.100 | 8.330e-13 | 6.561e-3 | 1.377e-7 | 6.238e-3 |
| Resonance | BackwardEuler | 1e-3 | 1 | 12000 | 1.000 | 8.331e-10 | 6.561e-3 | 7.550e-15 | 6.238e-3 |
| Resonance | Trapezoidal | 1e-2 | 1000 | 3272 | 10.000 | 8.313e-7 | 4.197e-5 | 4.779e-6 | 8.135e-6 |
| Resonance | Trapezoidal | 1e-3 | 1000 | 12000 | 1.000 | 8.331e-10 | 1.250e-6 | 7.550e-15 | 1.039e-6 |
| Resonance | Trapezoidal | 1e-4 | 1000 | 12001 | 0.100 | 8.330e-13 | 1.462e-6 | 1.377e-7 | 1.127e-6 |
| Resonance | Trapezoidal | 1e-3 | 1 | 12000 | 1.000 | 8.331e-10 | 1.250e-6 | 7.550e-15 | 1.039e-6 |
| Resonance | Gear | 1e-2 | 1000 | 3272 | 10.000 | 8.313e-7 | 6.903e-5 | 4.779e-6 | 5.736e-5 |
| Resonance | Gear | 1e-3 | 1000 | 12000 | 1.000 | 8.331e-10 | 5.370e-6 | 7.550e-15 | 4.381e-6 |
| Resonance | Gear | 1e-4 | 1000 | 12001 | 0.100 | 8.330e-13 | 5.431e-6 | 1.377e-7 | 4.380e-6 |
| Resonance | Gear | 1e-3 | 1 | 12000 | 1.000 | 8.331e-10 | 5.370e-6 | 7.550e-15 | 4.381e-6 |
