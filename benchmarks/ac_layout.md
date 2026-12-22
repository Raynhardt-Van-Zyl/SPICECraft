# Sparse RC sweep comparison

Compare the compiled single-worker RC path to the previous sweep-local symbolic
cache. Both versions validate every solution with the kernel's original-equation
residual check. Run these commands on the compiled-layout branch with Rust and
Python 3.10 or newer.

```sh
git worktree add --detach ../before-layout 602c1c2
(cd ../before-layout && cargo build --release --locked --bin spicecraft)
cargo build --release --locked --bin spicecraft
python3 benchmarks/ac_layout.py ../before-layout/target/release/spicecraft target/release/spicecraft --pairs 8
```

The runner generates 65-point AC ladders. Each has one ideal voltage source.
The dimension includes its branch equation. Each capacitor returns to ground
or to the negative terminal of a floating drive. The 512-unknown grids start at
zero hertz, where the capacitors disappear from the numeric system. At all other
sizes they start at 1 Hz. Frequency spacing is 128 Hz.

The script checks frequency coordinates and all complex node voltages from CSV
within `1e-10 V + 1e-8 × |reference voltage|`. The test suite separately checks
source currents, near-zero outputs, superposed stamps, and changes to component
values between sweeps. A difference aborts the benchmark. Each timing includes
the complete CLI invocation and CSV generation. The runner skips one warmup pair,
alternates the order, and reports medians and median absolute deviations in ms.
The memory columns sample Linux VmHWM at the start of CSV output during warmup.
Treat the figures as observations. They can miss late allocations and vary with
the allocator, execution host and system load.

## Initial trial

A Linux x86-64 Xeon Platinum 8573C container with a four-CPU quota and rustc
1.100.1 produced these single-worker medians over eight measured pairs.
Every output matched the baseline at CSV precision. The 32 and 99 controls
use the original dense implementation in both binaries. Timing fluctuations
on the controls give a sense of run-to-run uncertainty.

| Unknowns | Return | Before (ms) | Compiled (ms) | Ratio |
| ---: | --- | ---: | ---: | ---: |
| 32 | Ground | 5.74 | 5.77 | 0.99× |
| 99 | Ground | 46.60 | 43.47 | 1.07× |
| 100 | Ground | 12.64 | 8.60 | 1.47× |
| 100 | Floating | 17.06 | 9.78 | 1.74× |
| 101 | Ground | 13.39 | 8.49 | 1.58× |
| 101 | Floating | 16.39 | 9.46 | 1.73× |
| 256 | Ground | 27.27 | 16.84 | 1.62× |
| 256 | Floating | 39.17 | 23.79 | 1.65× |
| 512 | Ground | 57.01 | 42.11 | 1.35× |
| 512 | Floating | 80.93 | 44.65 | 1.81× |
| 1,024 | Ground | 106.54 | 65.72 | 1.62× |
| 1,024 | Floating | 213.15 | 80.20 | 2.66× |

For the 1,024-unknown floating ladder, the two sampled memory high-water marks
were 7.12 and 7.35 MiB. The plan trades persistent, sweep-local slots for less
repeated work. Measure the crossover again for different devices, frequency
counts and hardware. Other circuits retain the general stamper.

The first prototype gave a roughly 0.37 nV discrepancy in the common mode of
the floating 512-unknown ladder at DC. Explicit zeros changed the sparse
factorization order. The plan now keeps the capacitor slots and factors only
active entries at such points. The regression test compares against fresh
solves at zero and positive frequencies.

## Timing the solver stages

Run the manual release test on an idle machine.

```sh
cargo test --release --locked --lib profile_compiled_ac -- --ignored --nocapture --test-threads=1
```

The profile uses grounded 1 kΩ ladders at 1 kHz. It checks each full complex
solution against a fresh stamp and checks the layout size at 100, 512, 1,024
and 4,096 unknowns. Each column reports the median of 21 calls after a warmup.
Sizes include the voltage source branch. The returned object's destruction is
outside the timed region.

- `compile_us` includes the initial stamp, column construction and symbolic
  analysis. `cold_stamp_us` measures one ordinary stamp. `symbolic_us` repeats
  symbolic analysis on the same columns in isolation. These costs overlap.
- `update_us` fills the coefficient buffer for a frequency. `numeric_us` factors
  it. `solve_us` includes RHS conversion and the triangular solve. `verify_us`
  checks the resulting complex phasors against every equation.
- `extra_correction_us` measures an additional residual computation, solve and
  update on the same factors, deliberately invoked even for a passing solution.
  Count it only if refinement is needed. The profile does not measure LU fill,
  process memory or parallel scheduling.

## Faster complex residual checks

Each row uses a shared scale for its real and imaginary parts. Taking the
maximum component exponent of each operand once gives the same scale as
inspecting all four products. The second pass still accumulates all signed
products in their original order. A regression test constructs 10,000
systems and compares the full row state with the original expansion.

These are medians in µs across eight pairs of the release profile above
on one pinned Xeon Platinum 8573C CPU using Rust 1.100.1. Compare
`db0583c` with `7cb1b48` in separate worktrees. Alternate the order of
the two binaries between pairs. On Linux, prefix the profile command with
`taskset -c 0` or choose another available CPU.

| Unknowns | Verify before | Verify after | Extra correction before | Extra correction after |
| ---: | ---: | ---: | ---: | ---: |
| 100 | 21.73 | 7.32 | 24.70 | 10.90 |
| 512 | 111.75 | 37.30 | 124.88 | 53.47 |
| 1,024 | 232.12 | 74.85 | 249.41 | 106.65 |
| 4,096 | 934.49 | 315.70 | 1,058.41 | 455.52 |

The roughly 3× improvement applies to verification alone. All twelve CLI
fixtures matched at CSV precision. Full sweep timing varied under load.
For instance the 1,024-unknown floating case went from 69.95 to 53.75 ms
and the grounded case went from 58.19 to 60.46 ms. Use the paired CLI
runner to measure the effect on a particular host.
