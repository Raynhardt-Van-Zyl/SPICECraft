# Sparse transient factorization reuse

A linear transient run keeps one sparse solver across timesteps and retries.
Every attempt still stamps all devices. The solver checks the complete
compressed-column structure, including the matrix dimensions, before reusing
a symbolic analysis. An entry that moves, vanishes or appears can require a
fresh analysis.

The last verified sparse numeric LU can also serve another right-hand side
if the dimension, all coordinates and **every coefficient bit** match.
Each solve still validates the input, checks the original equations and
applies the usual corrections. Failed solves drop the cached LU. A
row-scaled retry depends on the right-hand side, so its factors never enter
the cache. Branch names and results come from the current stamp.

The workspace belongs to one integration run. It retains one factorization
and the previous stamp’s coefficient table until the next matrix arrives.
A mismatch releases both before the replacement factorization. The
private Euler half-steps used to estimate passive UIC startup error borrow
this same workspace. Their history stays private. Tests count live sparse
factors through both first-try acceptance and rejection followed by retry.
The dense and nonlinear solve paths retain their existing behavior.

## Symbolic reuse

Run the [opt-in comparison](../spice-core/src/analysis/transient/sparse.rs)
from the repository root. On Linux, optionally prefix the command with
`taskset -c 0` to pin the process to an available CPU.

```sh
cargo test --release --locked --lib profile_transient_symbolic -- --ignored --nocapture --test-threads=1
```

Each circuit has a 1 V input and parallel filters. A series 1 mH inductor
feeds 1 kΩ and 1 nF in parallel to ground. The inductor reference direction
alternates between filters. The dimension includes branch currents. The
99-unknown dense control has one extra grounded resistor.

Both runs start from zero state and replay 48 intervals, alternating
0.25 µs and 0.5 µs. The trapezoidal integrator starts with backward Euler.
The cold path builds a new matrix and uses its private solver each time.
The reuse path builds the same matrices with a run-local sparse workspace
and clears the numeric LU between trials to isolate symbolic reuse.
Timing includes stamping, factorization, verification, history updates
and retaining node voltages and branch current maps. It excludes adaptive
step selection, parsing and output formatting.

The profile checks every sample for exact equality outside the timed block.
At 100, 512 and 1,024 unknowns the number of symbolic analyses falls from
48 to 1, with 48 numeric factorizations in both cases. The dense control
calls neither sparse routine. Separate tests cover adaptive grids, retries,
custom stamps, structural changes and all three integration methods.

### Release results

Each run used a warmup pair followed by seven measured pairs in alternating
order on one pinned Xeon Platinum 8573C CPU with rustc 1.100.1 on Linux
x86-64. Times are medians ± median absolute deviations in milliseconds for
all 48 steps. Speedup divides the cold median by the reuse median. The
last column gives the ratio from a second run on the same CPU.

| Unknowns | Cold ms | Reuse ms | Speedup | Repeat |
| ---: | ---: | ---: | ---: | ---: |
| 99 | 8.451 ± 0.050 | 8.534 ± 0.200 | 0.990× | 1.010× |
| 100 | 5.631 ± 0.300 | 4.687 ± 0.267 | 1.202× | 1.134× |
| 512 | 25.783 ± 0.272 | 23.095 ± 0.320 | 1.116× | 1.167× |
| 1,024 | 60.948 ± 2.595 | 55.807 ± 5.288 | 1.092× | 1.142× |

These measurements cover stable sparse layouts. Circuits whose active
patterns change every step can require just as many symbolic analyses
as the cold solver.

## Numeric reuse on a fixed grid

The [CLI comparison](transient_numeric.py) takes release binaries for the
symbolic-only baseline and the current implementation. For example, from
the repository root on Linux with CPU 0 available, run

```sh
git worktree add --detach ../spicecraft-symbolic 939bfa8
(cd ../spicecraft-symbolic && cargo build --release --locked --bin spicecraft)
cargo build --release --locked --bin spicecraft
taskset -c 0 python3 benchmarks/transient_numeric.py ../spicecraft-symbolic/target/release/spicecraft target/release/spicecraft
```

Both binaries run 192 trapezoidal steps from UIC on the same filter bank
with a 1 µV input, all inductors pointing toward the outputs and an
explicit maximum step. The script checks all 193 sample times, finite
probe values and byte-identical CSV output for the first output voltage
and inductor current. Timing includes process launch, parsing, startup,
integration and writing both traces. Unit tests compare every node and
branch with independent solves for all three integration methods.

The binary grid uses a step of 2⁻²² s. The decimal grid requests 250 ns.
On this second grid, subtracting successive sample times can produce
slightly different intervals and matrix coefficients. They receive the
same strict comparison. The changing case uses the binary grid plus
`Bshunt n0 0 I={time*V(n0)}` to change one coefficient on every step.

### Release results

These measurements compare `939bfa8` with `9563ce6`. One warmup
and seven measured pairs alternated order on the same machine and CPU
as above. Wall times are medians ± median absolute deviations,
in milliseconds. The CPU column compares median child process user plus
system times. Both ratios divide the baseline by the current median.

| Unknowns | Grid | Symbolic only ms | Numeric reuse ms | Wall ratio | CPU ratio |
| ---: | :--- | ---: | ---: | ---: | ---: |
| 99 | decimal | 38.029 ± 1.026 | 38.583 ± 0.824 | 0.986× | 0.970× |
| 100 | binary | 27.347 ± 6.513 | 22.471 ± 5.475 | 1.217× | 1.277× |
| 100 | decimal | 21.927 ± 0.720 | 20.531 ± 0.928 | 1.068× | 1.064× |
| 100 | changing | 28.171 ± 1.360 | 28.927 ± 0.714 | 0.974× | 0.979× |
| 512 | binary | 98.355 ± 2.614 | 77.778 ± 2.004 | 1.265× | 1.263× |
| 512 | decimal | 96.789 ± 2.086 | 87.551 ± 3.039 | 1.106× | 1.105× |
| 512 | changing | 126.678 ± 3.032 | 130.085 ± 1.588 | 0.974× | 0.973× |
| 1,024 | binary | 193.653 ± 10.683 | 157.127 ± 4.499 | 1.232× | 1.235× |
| 1,024 | decimal | 187.185 ± 2.126 | 172.341 ± 2.918 | 1.086× | 1.087× |
| 1,024 | changing | 253.324 ± 9.113 | 253.786 ± 2.347 | 0.998× | 0.987× |

Comparing the coefficient tables costs time when a matrix changes on
every trial. On the changing grids this added up to 2.7% to the median.
At 1,024 unknowns, Linux `VmHWM` sampled during warmup at the first
buffered CSV read was 6.13–6.24 MiB for the baseline and 6.27–6.49 MiB
with reuse. These process measurements include the CLI and startup.
They can miss subsequent peaks and vary with allocator behavior. Factor
storage on other circuits depends on fill.
