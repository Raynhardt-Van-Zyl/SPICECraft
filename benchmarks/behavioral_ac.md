# Affine behavioral AC sources

The [behavioral sweep](behavioral_ac.py) realizes the same small-signal
amplifiers as the [controlled-source study](controlled_ac.md). Each stage
has four nodes and three extra branch currents. A pair of B voltage
sources replace E and H, and one B current source combines F and G.
All expressions have nonzero DC offsets. Their AC contributions vanish
even at the zero-frequency sample.

## Reproduce

Use Python 3.10 or later. Both builds use default sparse LU, including the
[worker budget change](sparse_workers.md). The baseline stamps the complete
circuit once per frequency. The candidate resolves branch references and
loads the static coefficients once per eligible sweep.

```sh
git worktree add --detach ../behavioral-before a1d456192054430e10cc6641b3686c97debc8906
git worktree add --detach ../behavioral-after da82fde90c4bd62aaa71a4f5f3082f064ca7fdb2
(cd ../behavioral-before && cargo build --release --locked --bin spicecraft --target-dir target)
(cd ../behavioral-after && cargo build --release --locked --bin spicecraft --target-dir target)
python3 -B benchmarks/behavioral_ac.py --pairs 8 \
  --baseline ../behavioral-before/target/release/spicecraft \
  --candidate ../behavioral-after/target/release/spicecraft
```

## Electrical checks

At each frequency the first behavioral voltage equals twice the input
phasor. Its branch current is the negative of the current into a loaded
inductor and the local 1 pS shunt. The second voltage equals 500 Ω times
that branch current. Its own signed current feeds the output stage, where
the behavioral current injects 1.5 times that current plus the input
voltage divided by 1 kΩ. Both current references point to later devices.

Reuse the [independent stage equations](controlled_ac.py) to check all
node magnitudes and phases and seven signed complex branch currents at
65 points from DC to 64 MHz. Comparisons allow 1e−8 relative or 2e−10
absolute in volts, amperes and radians. Each run also requires identical
CSV across builds, repetitions and worker counts. The
[feedback fixture](../spice-core/tests/compiled_behavioral_ac.rs) exercises
self references, cancellation, visitor termination and a node named time.

## Measurements

Linux x86-64, Xeon Platinum 8573C, five CPUs available and a four-core
quota, rustc 1.100.1. Each row reports one warmup pair followed by eight
alternating timed pairs of fresh processes. Medians and median absolute
deviations are in milliseconds. Times include startup, parsing, solving
and node CSV. Each speedup compares builds at the same worker count.

### Run 1

| Stages | AC unknowns | Workers | Baseline | MAD | Candidate | MAD | Speedup |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 4 | 30 | 1 | 6.176 | 0.123 | 6.274 | 0.143 | 0.98× |
| 4 | 30 | 4 | 9.048 | 0.761 | 8.617 | 0.398 | 1.05× |
| 14 | 100 | 1 | 14.000 | 0.248 | 6.107 | 0.340 | 2.29× |
| 14 | 100 | 4 | 18.864 | 0.837 | 7.359 | 0.272 | 2.56× |
| 72 | 506 | 1 | 55.788 | 0.998 | 20.368 | 0.462 | 2.74× |
| 72 | 506 | 4 | 62.525 | 2.342 | 19.120 | 0.436 | 3.27× |

### Run 2

| Stages | AC unknowns | Workers | Baseline | MAD | Candidate | MAD | Speedup |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 4 | 30 | 1 | 6.204 | 0.327 | 6.268 | 0.100 | 0.99× |
| 4 | 30 | 4 | 8.339 | 0.464 | 8.552 | 0.288 | 0.98× |
| 14 | 100 | 1 | 14.545 | 0.406 | 6.343 | 0.311 | 2.29× |
| 14 | 100 | 4 | 19.215 | 0.994 | 6.845 | 0.606 | 2.81× |
| 72 | 506 | 1 | 56.659 | 0.632 | 22.110 | 0.747 | 2.56× |
| 72 | 506 | 4 | 63.857 | 2.460 | 24.669 | 1.449 | 2.59× |

The sparse examples improved by 2.29–3.27×. The dense control stayed close
to parity. The 100-unknown stage bank was faster with one worker in both
runs. At 506 unknowns, the fastest worker count varied between runs.
These gains primarily come from eliminating repeated preparation.
