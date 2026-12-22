# Controlled-source AC sweeps

The [benchmark](controlled_ac.py) compares per-frequency stamping with a
fixed sparse layout for E, F, G and H cards. All four stamps are constant
in frequency. Current controls still respond to the changing phasors
because they reference columns of the matrix.

## Reproduce

Use Python 3.10 or newer. The baseline includes fixed-bias transistors.
The second build adds the four controlled-source stamps to the plan.

```sh
git worktree add --detach ../ctrl-before 0a02d09760356e1da9375916dec691df3b42b255
git worktree add --detach ../ctrl-after 20dbc4e09e3744d497509df6dc5acdef159c874e
(cd ../ctrl-before && cargo build --release --locked --bin spicecraft --target-dir target)
(cd ../ctrl-after && cargo build --release --locked --bin spicecraft --target-dir target)
python3 -B benchmarks/controlled_ac.py --pairs 10 \
  --baseline ../ctrl-before/target/release/spicecraft \
  --candidate ../ctrl-after/target/release/spicecraft
```

The [runner](ac_compare.py) checks the full node and selected current
CSV byte for byte between builds, worker counts and repeated runs.
The full node run includes parsing, setup, AC solves and formatting.
A warmup pair precedes ten alternating timed pairs for each worker count.
Each group covers 65 frequencies from DC to 64 MHz. The small control has
30 unknowns. The other cases have 100 and 506 unknowns, with three current
unknowns and four node voltages per stage plus the shared source.

## Electrical checks

E doubles the 1 V drive at 30°. A 10 µH series inductor drives 22 pF
in parallel with 1 kΩ or 2 kΩ. Given load admittance `Y` including the
1 pS node shunt, the load voltage is `V(E) / (1 + jωL Y)`. This formula
works at DC. The current into E equals the negative of the inductor current
and the E output shunt current combined.

H senses the current into E with a gain of 500 Ω and drives a 2 kΩ load.
F injects 1.5 times the current into H. G uses reversed control pins and
adds 1 mS times the drive voltage to the same 1 kΩ and 47 pF output. Both
current controls precede their controlling branches in the deck.

The script checks every node magnitude and phase. A separate probe run
checks signed real and imaginary currents into the shared drive and into
E, H and L for both load values. Tolerances are 1e−8 relative or 2e−10
absolute in volts, amperes and radians. The [Rust regression](../spice-core/tests/compiled_controlled_ac.rs)
also covers coupled windings, unknown controls and failure ordering.

## Measurements

Linux x86-64, Xeon Platinum 8573C, five logical CPUs, four-core quota and
rustc 1.100.1. Medians and median absolute deviations are in milliseconds.
Ratios compare builds at the same worker count.

### Run 1

| Stages | AC unknowns | Workers | Baseline | MAD | Candidate | MAD | Speedup |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 4 | 30 | 1 | 5.244 | 0.376 | 5.166 | 0.161 | 1.02× |
| 4 | 30 | 4 | 6.711 | 0.880 | 6.212 | 0.342 | 1.08× |
| 14 | 100 | 1 | 10.216 | 0.408 | 6.899 | 0.154 | 1.48× |
| 14 | 100 | 4 | 12.804 | 1.903 | 7.546 | 0.867 | 1.70× |
| 72 | 506 | 1 | 39.966 | 2.372 | 22.621 | 1.691 | 1.77× |
| 72 | 506 | 4 | 36.058 | 0.972 | 19.148 | 0.983 | 1.88× |

### Run 2

| Stages | AC unknowns | Workers | Baseline | MAD | Candidate | MAD | Speedup |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 4 | 30 | 1 | 5.943 | 0.644 | 5.667 | 0.519 | 1.05× |
| 4 | 30 | 4 | 6.846 | 0.585 | 7.188 | 1.041 | 0.95× |
| 14 | 100 | 1 | 10.342 | 0.529 | 7.957 | 1.674 | 1.30× |
| 14 | 100 | 4 | 13.823 | 2.176 | 6.463 | 0.504 | 2.14× |
| 72 | 506 | 1 | 38.131 | 2.181 | 22.417 | 0.621 | 1.70× |
| 72 | 506 | 4 | 34.786 | 2.022 | 18.909 | 0.714 | 1.84× |

The dense control varied between 0.95× and 1.08×. The two sparse
cases improved by 1.30–2.14×. At 506 unknowns, the compiled sweep
took 22.4–22.6 ms on one worker and 18.9–19.1 ms on four. These
results apply to the measured load family. Pool startup and serial
output can still dominate a small sweep.
