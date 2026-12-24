# Fixed-bias diode AC sweeps

Compile the constant small-signal terms and sparse layout after the DC
operating point. Each frequency still needs its own numerical LU, solution
and residual check. The [analysis guide](../ANALYSES.md#compiled-ac-sweeps)
describes which devices can share the layout.

## Reproduce

Use Python 3.10 or newer. From a checkout containing the benchmark, build
the original solver and the first compiled implementation in two clean
worktrees. Keep separate targets and use the same compiler and flags.

```sh
git worktree add --detach ../ac-before 0afd4eeeac1f29db1677a53147bb4dd5b0737286
git worktree add --detach ../ac-after 5fcb721ef7b1d6afc456d6c8504e9fa918897a99
(cd ../ac-before && cargo build --release --locked --bin spicecraft --target-dir target)
(cd ../ac-after && cargo build --release --locked --bin spicecraft --target-dir target)
python3 -B benchmarks/diode_ac.py --baseline ../ac-before/target/release/spicecraft \
  --candidate ../ac-after/target/release/spicecraft --pairs 10
```

Each trial starts a fresh process and captures the full node CSV for 65
linear frequencies from DC to 64 MHz. Times include startup, parsing, DC
bias, the worker pool, AC analysis and CSV output. The harness discards
one warmup pair, then alternates which binary runs first. Speedup divides
the baseline median by the candidate median at the **same worker count**.

## Electrical checks

A shared 1 V supply with a unit AC phasor at 30° drives alternating 1 kΩ
and 2 kΩ loads. Each load terminates in a diode with 22 Ω series resistance,
1 nA saturation current, 47 pF zero-bias depletion capacitance and 12 ns
transit time. Each diode contributes a terminal and a private anode. Two
more unknowns represent the drive voltage and source current.

The [harness](diode_ac.py) bisects the DC junction voltage for both loads.
It computes slope `g`, depletion and diffusion capacitance `C`, then reduces
`Y = g + jωC` to `Y / (1 + 22 Ω × Y)` at the terminal. The node shunt is
external to the junction. Summing branch currents and the source shunt gives
the signed current into the positive supply terminal. Checks cover every
node magnitude and phase, plus a separate untimed run for the real and
imaginary supply current and selected phases. Tolerances are 1e−8 relative
or 2e−10 absolute in volts, amperes and radians. Both binaries and both
worker counts must also produce identical CSV bytes, including timed runs.

## Results

Linux x86-64, Xeon Platinum 8573C, five logical CPUs allowed with a four-core
CPU quota, rustc 1.100.1, locked release builds. Two independent runs follow.
Times and median absolute deviations (MAD) are in milliseconds.

### Run 1

| Diodes | AC unknowns | Workers | Baseline | MAD | Candidate | MAD | Speedup |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 16 | 34 | 1 | 5.974 | 0.240 | 6.167 | 0.211 | 0.97× |
| 16 | 34 | 4 | 7.725 | 0.547 | 7.358 | 0.863 | 1.05× |
| 128 | 258 | 1 | 26.961 | 4.599 | 18.588 | 4.242 | 1.45× |
| 128 | 258 | 4 | 24.107 | 2.740 | 12.837 | 1.496 | 1.88× |
| 256 | 514 | 1 | 43.871 | 1.153 | 23.430 | 1.072 | 1.87× |
| 256 | 514 | 4 | 43.721 | 3.907 | 26.147 | 4.842 | 1.67× |

### Run 2

| Diodes | AC unknowns | Workers | Baseline | MAD | Candidate | MAD | Speedup |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 16 | 34 | 1 | 5.662 | 0.245 | 5.764 | 0.233 | 0.98× |
| 16 | 34 | 4 | 7.000 | 0.227 | 7.375 | 0.377 | 0.95× |
| 128 | 258 | 1 | 22.135 | 0.521 | 12.089 | 1.121 | 1.83× |
| 128 | 258 | 4 | 22.792 | 2.071 | 10.774 | 0.357 | 2.12× |
| 256 | 514 | 1 | 49.167 | 6.052 | 28.481 | 4.237 | 1.73× |
| 256 | 514 | 4 | 40.781 | 2.765 | 23.657 | 2.376 | 1.72× |

The sparse cases improved by 1.45–2.12×. The 34-unknown dense control
showed no consistent change. Four workers sometimes took longer than one
on the same build. Pool overhead, bias and CSV formatting all contribute
to the elapsed time. These measurements cover this load family only.
