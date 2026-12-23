# Sparse AC sweep comparisons

Compare the compiled single-worker RC path to the previous sweep-local symbolic
cache. Both versions validate every solution with the kernel's original-equation
residual check. Use Rust and Python 3.10 or newer. The second commit follows the
first directly and adds the compiled layout.

```sh
git worktree add --detach ../before-layout 602c1c2
git worktree add --detach ../after-layout 08c16ac
(cd ../before-layout && cargo build --release --locked --bin spicecraft --target-dir target)
(cd ../after-layout && cargo build --release --locked --bin spicecraft --target-dir target)
python3 benchmarks/ac_layout.py ../before-layout/target/release/spicecraft ../after-layout/target/release/spicecraft --pairs 8
```

To measure `main`, build it and give its path as the second argument. The result
then includes all later changes.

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

## Ordered parallel collection

Run the paired measurement on an idle machine with at least four available CPUs.

```sh
cargo test --release --locked --lib profile_compiled_batches -- --ignored --nocapture --test-threads=1
```

Both paths retain every point. The caller runs the visitor and pushes each
verified point into a preallocated vector for `caller_ms`. This exercises the
original scheduling strategy, which enters a new scope for every batch.
For `pool_ms` the collector enters the private Rayon pool once and runs the
same bounded batches there. The batch width equals the worker count. Each
batch joins before the next one starts, preserving the first failure in
frequency order. Streaming consumers still receive callbacks on the caller.

Each run compiles one grounded RC ladder, solves the same linear grid from
1 Hz in 1 Hz steps and stores all phasors and branch currents. The timing
includes plan compilation and result allocation. Grid construction, pool
startup, result comparison and destruction are outside the timed interval.
The benchmark checks every sample against the serial solver. After one
warmup pair it alternates execution order over eight measured pairs. The
table reports median wall times and median absolute deviations in ms.

### Results at `b52c4ae` with batch scheduling

These measurements use the solver from `b52c4ae` with the batch scheduling
change on a Linux x86-64 Xeon Platinum 8573C container with a four-CPU quota
and Rust 1.100.1. Each section has a 1 kΩ resistor and a capacitor of
`1e-6 / n²` F. The dimension `n` includes the voltage source branch.
Speedup divides the caller median by the pool median. The final column
shows a separate repeat using `taskset -c 0-3` before the command above.

| n | Points | Workers | Caller ms ± MAD | Pool ms ± MAD | Speedup | Pinned repeat |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 100 | 1,024 | 2 | 42.81 ± 2.60 | 22.40 ± 0.82 | 1.91× | 1.56× |
| 100 | 1,024 | 4 | 50.41 ± 0.56 | 44.61 ± 1.01 | 1.13× | 1.12× |
| 130 | 1,024 | 2 | 58.57 ± 10.33 | 28.99 ± 0.67 | 2.02× | 1.30× |
| 130 | 1,024 | 4 | 58.04 ± 2.18 | 50.75 ± 1.14 | 1.14× | 1.03× |
| 512 | 256 | 2 | 38.99 ± 0.44 | 30.48 ± 0.47 | 1.28× | 1.14× |
| 512 | 256 | 4 | 35.73 ± 2.01 | 33.08 ± 2.20 | 1.08× | 0.96× |
| 1,024 | 128 | 2 | 35.70 ± 0.69 | 31.93 ± 1.42 | 1.12× | 1.08× |
| 1,024 | 128 | 4 | 32.62 ± 1.29 | 31.74 ± 1.60 | 1.03× | 1.04× |

The largest savings occurred on long sweeps of small sparse systems with
two workers. Four workers could be slower than two. In the pinned repeat
the 512-unknown ladder took 34.06 ms on the caller and 35.38 ms in the pool
with four workers. These measurements compare dispatch costs within the AC
solver and exclude CSV output. Remeasure on the target machine, particularly
when other workloads compete for CPU time.

## Sparse AC workspace requirements

Run the opt-in profile from the repository root.

```sh
cargo test --release --locked --lib profile_ac_workspace -- --ignored --nocapture --test-threads=1
```

The profile adds a 1 pF capacitor between the first and last resistor outputs
of each grounded ladder. Its two off-diagonal entries vanish at DC. The
compiled solve then factors a filtered matrix. At 1 kHz it uses the full
plan. At both frequencies the test checks the complete complex solution,
matrix shape, column offsets and row indices against a fresh sparse solve.

The `csc_bytes` column counts the active compressed-column input arrays
(column offsets, row indices and complex values). For both paths the profile
repeats symbolic analysis with faer 0.24.0's default settings on those exact
columns. It checks that faer requests identical buffer sizes and alignments
for numeric LU and for a solve with one right-hand side. These temporary
buffers have separate lifetimes. Their sizes exclude the factors, other
solver state, spare capacity and allocator overhead. For process memory
samples see the CLI comparison above.

On Linux x86-64 with rustc 1.100.1, both paths requested 64-byte alignment
and the same scratch sizes at both frequencies. All table sizes are bytes.

| Unknowns | Active CSC at DC | Active CSC at 1 kHz | Numeric LU scratch | Solve scratch |
| ---: | ---: | ---: | ---: | ---: |
| 100 | 7,936 | 7,984 | 4,096 | 1,600 |
| 512 | 40,896 | 40,944 | 20,480 | 8,192 |
| 1,024 | 81,856 | 81,904 | 40,960 | 16,384 |
| 4,096 | 327,616 | 327,664 | 163,840 | 65,536 |

### Sparse LU fill

The same command measures factor storage separately. At 4,096 unknowns
the bridge capacitor adds two active matrix entries at 1 kHz. The L and U
arrays grow by 196,368 bytes even though the scratch requirements stay
the same.

faer 0.24.0's high-level LU hides the factor arrays. The profile replays
the active matrix with its public `SimplicialLu` API. It checks each
coefficient against a fresh stamp and requires the default LU workspace
layout to match the simplicial request and differ from the forced
supernodal request. It uses the default column permutation and checks
both row permutation arrays against the default numeric factorization.
The complete complex solution must match both SPICECraft solves exactly.
The profile stops if these checks fail.

`l_nnz` and `u_nnz` count stored slots from the replay's public factor
views, including any explicit zeros. Each factor stores its diagonal.
`fill_slots` is `l_nnz + u_nnz − n − active_nnz`, counting the diagonal
once. `lu_csc_bytes` counts both factors' column offsets plus one row
index and one complex value per stored slot, including both diagonals.
On this Linux x86-64 build with rustc 1.100.1, that amounts to
`16 × (n + 1) + 24 × (l_nnz + u_nnz)` bytes. These active array sizes
exclude spare capacity, permutations, symbolic analysis, temporary
buffers and allocator overhead.

| Unknowns | Hz | L slots | U slots | Fill slots | L and U bytes |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 100 | 0 | 199 | 200 | 2 | 11,192 |
| 100 | 1,000 | 294 | 295 | 190 | 15,752 |
| 512 | 0 | 1,023 | 1,024 | 2 | 57,336 |
| 512 | 1,000 | 1,530 | 1,531 | 1,014 | 81,672 |
| 1,024 | 0 | 2,047 | 2,048 | 2 | 114,680 |
| 1,024 | 1,000 | 3,066 | 3,067 | 2,038 | 163,592 |
| 4,096 | 0 | 8,191 | 8,192 | 2 | 458,744 |
| 4,096 | 1,000 | 12,282 | 12,283 | 8,182 | 655,112 |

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

## Uncoupled inductor sweeps

Run the serial solver comparison on an idle machine. On Linux, prefix the
command with `taskset -c 0` to pin it to one available CPU.

```sh
cargo test --release --locked --lib profile_compiled_inductors -- --ignored --nocapture --test-threads=1
```

Each bank has a 1 V, 30° source and parallel filters. A series 20 mH
inductor feeds a 1 kΩ load. The RLC version adds 200 nF across each load.
The reference directions alternate between windings. The grid has 65
frequencies from DC through 1,600 Hz, including the change of active
pattern after DC.

Both serial paths start each sweep with a fresh solver and reuse symbolic
analysis across matching patterns. The ordinary path stamps a matrix at
every frequency. The compiled path includes building the shared layout
once. Both retain full complex solution vectors and verify the original
equations. The profile checks every voltage and signed branch current for
exact equality after timing. It excludes grid generation, named result
maps and file I/O.

The table reports medians ± median absolute deviations in milliseconds
over eight pairs after a warmup pair. The order alternates between pairs.
These measurements used one pinned Xeon Platinum 8573C CPU with rustc
1.100.1 on Linux x86-64. The last column shows a second run.

| Unknowns | Network | Ordinary ms | Compiled ms | Speedup | Repeat |
| ---: | :--- | ---: | ---: | ---: | ---: |
| 100 | RL | 5.48 ± 0.19 | 2.59 ± 0.16 | 2.12× | 1.98× |
| 100 | RLC | 4.69 ± 0.18 | 1.48 ± 0.01 | 3.17× | 3.06× |
| 512 | RL | 27.47 ± 0.41 | 11.96 ± 0.55 | 2.30× | 2.46× |
| 512 | RLC | 24.71 ± 1.13 | 7.39 ± 0.28 | 3.34× | 3.51× |
| 1,024 | RL | 55.75 ± 1.26 | 24.01 ± 0.33 | 2.32× | 2.27× |
| 1,024 | RLC | 47.18 ± 0.50 | 14.81 ± 0.39 | 3.19× | 3.34× |

## Disjoint coupled inductor sweeps

The same [inductor benchmark](#uncoupled-inductor-sweeps) also reports
`coupled` rows. It pairs adjacent 20 mH windings in each RLC bank, alternating
the coupling coefficient between +0.5 and −0.5. The final winding remains
uncoupled. At DC the solver omits both mutual entries and the two inductive
diagonal terms for each pair. All positive frequencies use the shared
layout. The [transformer tests](../spice-core/src/analysis/ac/couplings.rs)
check winding orientation, signed currents and power balance independently.

Two runs used the same pinned CPU and eight-pair protocol described above.
Other builds shared the host. The table reports wall-time medians ± median
absolute deviations in milliseconds. The large variation between runs
limits how well these timings predict performance on another system.

| Unknowns | Pairs | Ordinary | Compiled | Ordinary repeat | Compiled repeat |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 100 | 24 | 9.76 ± 3.44 | 2.20 ± 0.31 | 6.54 ± 0.63 | 2.03 ± 0.13 |
| 512 | 127 | 42.06 ± 9.73 | 15.21 ± 4.48 | 36.27 ± 4.39 | 16.26 ± 5.17 |
| 1,024 | 255 | 145.98 ± 26.17 | 51.56 ± 14.40 | 60.55 ± 1.80 | 19.37 ± 0.46 |
