# Coupled winding startup accuracy

With coupling 0.99 and a 1 V drive, adaptive startup reduced the peak
voltage error from 99 mV to 1 µV on a loaded winding pair. For the
shorted secondary, error fell from 198 mV to 2 µV and the number of
accepted intervals rose from 190 to 1,949.

[Reproduce the measurements](../spice-core/tests/passive_mutual.rs) from the
repository root. The test uses the Rust API and requires no external simulator.

```sh
cargo test --locked -q -p spice-core --test passive_mutual -- --nocapture --test-threads=1
```

The first fixture has equal windings and resistive terminations. Both initial
currents are zero. The shorted case replaces `R2` with `V2 s 0 0`.

```spice
* Loaded windings
V1 in 0 1
R1 in p 1k
L1 p 0 1m
R2 s 0 1k
L2 s 0 1m
K1 L1 L2 .99
.tran 20n 2u uic
.end
```

## Analytical reference

Write `R = 1 kΩ`, `L = 1 mH`, `Y = 1/R + 1 pS` including the solver's
node shunt, and `V0 = Vin/(R Y)`. Both branch currents are positive into
the first terminal. With `M = kL`, the sum and difference of winding voltages
decay independently with time constants `(L+M)Y` and `(L−M)Y`.

```text
E± = exp(−t / ((L ± M) Y))
Vp = V0 (E+ + E−) / 2
Vs = V0 (E+ − E−) / 2
I1 = Vin/R − Y Vp
I2 = −Y Vs
```

Reversing the sign of `k` swaps the two modes and reverses both secondary
signals. With an ideal short, `Vs = 0` keeps the secondary flux linkage
`M I1 + L I2` at zero. Then `I2 = −k I1` and `Vp = V0 exp(−t/(L (1−k²) Y))`.
The primary current still follows the equation above.

## Measurements

The [baseline](https://github.com/Raynhardt-Van-Zyl/SPICECraft/commit/7a2009c0a9e7a1c24dfbf40daf016e28fcda3280)
adds the original tests to the solver at `8a416bc` and fails two of the three.
At `k = 0.99` the fast time constant is about 10 ns. Before refinement,
the first Euler step spanned 20 ns and produced 0.328358 V on the secondary.
The exact solution gives 0.427332 V. With a short circuit the solver gave
0.332220 V on the primary at 40 ns, where the exact solution gives 0.133982 V.

The runs use adaptive UIC with no explicit `TMAX`, trapezoidal integration
after the first Euler step, `reltol = 1e−3`, `abstol = 1e−6` and a 2 µs stop.
The baseline negative coupling row uses a 1 mV drive. All other baseline
rows use 1 V. Errors are absolute differences divided by the drive
amplitude. Each peak is the larger error across the two
windings at any accepted sample, measured against the formula at the same time.
Different runs sample different times. These peaks exclude interpolation and
can miss extrema between samples.

The baseline took zero private half steps and rejected no startup intervals.

| Secondary | k | TSTEP (ns) | Accepted | Peak (µV/V) | Peak (nA/V) |
|---|---:|---:|---:|---:|---:|
| 1 kΩ | 0.99 | 20 | 3,256 | 99,024 | 99,024 |
| 1 kΩ | −0.99 | 20 | 12 | 99,024 | 99,024 |
| 1 kΩ | 0.999 | 2 | 3,349 | 98,999 | 98,999 |
| Short | 0.99 | 40 | 190 | 198,238 | 198,238 |

With [adaptive winding probes](https://github.com/Raynhardt-Van-Zyl/SPICECraft/commit/c0c5ca853f23314c2753ceb15f7289f5994ee386)
each row below rejected 10 full startup trials and used 20 private Euler
half steps. The accepted count excludes these trials and the time-zero bias.
Measurements used Rust 1.100.1 on Linux x86-64.

| Secondary | k | Drive | TSTEP (ns) | First (ps) | Accepted | Peak (µV/V) | Peak (nA/V) |
|---|---:|---:|---:|---:|---:|---:|---:|
| 1 kΩ | 0.99 | 1 V | 20 | 20 | 2,099 | 0.997 | 0.997 |
| 1 kΩ | −0.99 | 1 V | 20 | 20 | 2,099 | 0.997 | 0.997 |
| 1 kΩ | −0.99 | 1 mV | 20 | 20 | 1,980 | 9.057 | 9.057 |
| 1 kΩ | 0.999 | 1 V | 2 | 2 | 2,116 | 0.997 | 0.997 |
| Short | 0.99 | 1 V | 40 | 40 | 1,949 | 2.013 | 2.013 |

The test checks both voltages and both signed currents within 4 µV and
4 nA for a 1 V drive. For the 1 mV drive the limits are 10 nV and 10 pA.
The error columns agree at this precision because a 1 kΩ resistor maps
each microvolt to one nanoampere.

## Limits

- **Small signals over longer runs.** Extending the 1 mV run to 20 µs
  raised peak error to 161.7 nV and 161.7 pA over 2,014 accepted steps.
  The voltage controller scales by at least 1 V. The slope controller
  retains a fraction of the peak slope as a floor, so the slow tail can
  take larger steps after the rapid mode decays. The longer test compares
  both errors on a voltage scale against 1 µV.
- **Minimum step.** At `k = 0.9999`, the fast time constant is about 100 ps.
  With a 1 V drive, a 20 ns request and a 20 ns stop, the default 20 ps
  minimum left **7.301 mV** of peak error over 59 accepted steps.
  Setting `analysis.timestep_controller.min_timestep = 1e-13` reduced
  the first interval to 0.153 ps and peak error to 0.868 µV, at the cost
  of 1,951 accepted steps, 17 rejections and 36 private half steps.
- **Explicit limits.** With `.tran 20n 20n 0 20n uic`, the matched 0.99
  pair retains the requested Euler interval and the original secondary
  voltage of 0.328358 V. No private trial is taken.
- **Scope.** These tests cover linear, disjoint winding pairs under DC
  drive. Perfect coupling and groups sharing a winding are outside the
  startup estimate. It weights individual winding currents by `√L`,
  omitting the mutual term in the magnetic energy.
