# Experimental direct solves for triangular AC sweeps

For a fixed voltage rail and separate amplifier stages, the rail voltage
may be the first known quantity. Substituting it into each drain equation
determines that stage's output. The source currents then follow from
current balance. In this case every equation can be solved by division
and substitution. A numerical LU is unnecessary.

The [block experiment](ac_partitions.md) found this case useful. Many
small matrix factorizations proved costly on more tightly coupled
systems. The opt-in solver accepts **only** circuits that reduce to
individual scalar equations, and it keeps the normal worker budget.
Workers can still process different frequencies concurrently. No pool
is created inside an individual solve.

## Scope and safeguards

- The compiled AC plan first builds its standard symbolic layout. Count
  the unknowns in each row of the structural pattern. A row with just
  one unknown determines its pivot. Remove that column and repeat,
  ordering the ready columns by original index at each level.
- Compile once per sweep. Keep the usual LU path if any rows remain.
  During a solve, skip inactive off-diagonal entries. A vanished or
  subnormal pivot, a pivot too small relative to its column, nonfinite
  division, or complete quotient underflow sends the point back to LU.
- Check the original equations using the same residual and refinement
  code as the ordinary solve. A failed check retries with the ordinary
  solver, which retains responsibility for diagnostics.
- Substitution changes floating-point order. The feature is off by
  default. Rebuilding without it restores the ordinary solver.

## Reproduce

From this change with Python 3.10 or newer, build the measured runtime
revision in two target directories. Both builds use the same Rust source.

```sh
git worktree add --detach ../scalar-ac 8a3c06da189e9518ed3cfdde6c6dd4917d947176
(cd ../scalar-ac && cargo build --release --locked --bin spicecraft --target-dir target/ordinary)
(cd ../scalar-ac && cargo build --release --locked --bin spicecraft --features experimental-ac-scalar --target-dir target/experimental)
for family in fet diode; do
  python3 -B "benchmarks/${family}_ac.py" --pairs 10 --compare-phasors \
    --baseline ../scalar-ac/target/ordinary/release/spicecraft \
    --candidate ../scalar-ac/target/experimental/release/spicecraft
done
cargo test --locked --features experimental-ac-scalar --lib --test compiled_ac \
  --test compiled_diode_ac --test compiled_fet_ac
python3 -B -m unittest discover -s benchmarks -p test_ac_compare.py
```

The [comparison runner](ac_compare.py) normally requires byte-identical
CSV across builds. With `--compare-phasors` each build must reproduce
its own bytes with one and four workers and on every timed run. Both
builds must independently agree with the electrical solution and with
each other to 1e−8 relative or 2e−10 absolute in volts, amperes and
radians. Phase comparisons account for wrapping at ±π. Checks include
signed currents from a separate untimed probe run.

Each process solves 65 frequencies and returns the full node CSV.
The clock includes process startup, parsing, bias, scheduling and output.
After a warmup pair, ten alternating timed pairs give a median and
median absolute deviation (MAD), both in milliseconds. Speedup compares
the same worker count across builds.

## Two independent runs

> **Measured before the worker change.** These builds do not contain `42e1858`,
> which keeps sparse LU on the calling thread. That change alone made the
> 256-stage amplifier about twice as fast with one worker
> ([data](sparse_workers.md)). The speedup of 7.00 to 7.16 times below is
> therefore too high for `main`. Measure again before any decision.

Linux x86-64, Intel Xeon Platinum 8573C, five allowed CPUs, four-core
quota and rustc 1.100.1. The [amplifier bank](fet_ac.md) has a separate
drain unknown at each stage. The [diode bank](diode_ac.md) has coupled
terminal and internal anode equations and exercises the ordinary fallback.
The smallest circuits stay dense regardless of the feature.

### Amplifiers, run 1

| Stages | AC unknowns | Workers | Baseline | MAD | Candidate | MAD | Speedup |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 16 | 22 | 1 | 4.945 | 0.458 | 5.125 | 0.370 | 0.96× |
| 16 | 22 | 4 | 6.645 | 0.274 | 7.326 | 0.748 | 0.91× |
| 128 | 134 | 1 | 11.667 | 1.372 | 11.405 | 2.738 | 1.02× |
| 128 | 134 | 4 | 11.978 | 0.811 | 10.708 | 0.644 | 1.12× |
| 256 | 262 | 1 | 112.240 | 4.726 | 15.680 | 0.665 | 7.16× |
| 256 | 262 | 4 | 46.353 | 5.439 | 19.605 | 3.332 | 2.36× |

### Amplifiers, run 2

| Stages | AC unknowns | Workers | Baseline | MAD | Candidate | MAD | Speedup |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 16 | 22 | 1 | 4.727 | 0.146 | 4.608 | 0.051 | 1.03× |
| 16 | 22 | 4 | 6.214 | 0.166 | 6.697 | 0.630 | 0.93× |
| 128 | 134 | 1 | 11.949 | 1.431 | 13.551 | 4.094 | 0.88× |
| 128 | 134 | 4 | 12.967 | 1.733 | 10.205 | 1.478 | 1.27× |
| 256 | 262 | 1 | 108.894 | 2.862 | 15.551 | 1.279 | 7.00× |
| 256 | 262 | 4 | 59.182 | 9.039 | 20.303 | 3.261 | 2.91× |

### Series diodes, run 1

| Diodes | AC unknowns | Workers | Baseline | MAD | Candidate | MAD | Speedup |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 16 | 34 | 1 | 5.574 | 0.178 | 5.689 | 0.262 | 0.98× |
| 16 | 34 | 4 | 6.919 | 0.446 | 6.657 | 0.355 | 1.04× |
| 128 | 258 | 1 | 11.064 | 0.327 | 11.268 | 0.173 | 0.98× |
| 128 | 258 | 4 | 11.519 | 0.303 | 11.077 | 0.415 | 1.04× |
| 256 | 514 | 1 | 28.615 | 2.420 | 26.656 | 4.320 | 1.07× |
| 256 | 514 | 4 | 20.669 | 0.676 | 20.620 | 0.924 | 1.00× |

### Series diodes, run 2

| Diodes | AC unknowns | Workers | Baseline | MAD | Candidate | MAD | Speedup |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 16 | 34 | 1 | 6.071 | 0.593 | 6.057 | 0.330 | 1.00× |
| 16 | 34 | 4 | 8.295 | 0.570 | 7.923 | 0.740 | 1.05× |
| 128 | 258 | 1 | 13.190 | 0.927 | 13.400 | 1.912 | 0.98× |
| 128 | 258 | 4 | 13.264 | 1.313 | 13.831 | 2.292 | 0.96× |
| 256 | 514 | 1 | 22.267 | 2.380 | 23.817 | 2.797 | 0.93× |
| 256 | 514 | 4 | 19.640 | 0.706 | 21.086 | 0.867 | 0.93× |

The 256-stage amplifier improved by 7.00–7.16× at one worker and by
2.36–2.91× at four workers. One worker gave the lowest elapsed time on
this optimized circuit. The 128-stage bank was inconsistent at a single
worker, including a regression to 0.88×. The sparse diode controls ranged
from 0.93× to 1.07×. Eligibility checks add setup work to circuits that
cannot use the shortcut. These timings support keeping the feature
available for evaluation on specific designs. They do not establish a
general threshold for enabling it by default.
