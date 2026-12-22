# Sparse transient symbolic reuse

A linear transient run keeps one sparse solver across timesteps and retries.
Every attempt still stamps all devices. The solver checks the complete
compressed-column structure, including the matrix dimensions, before reusing
a symbolic analysis. An entry that moves, vanishes or appears can require a
fresh analysis. Each solve computes new numeric factors and verifies the
original equations. The workspace belongs to one integration run. The dense
and nonlinear solve paths retain their existing behavior.

## Reproduce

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
The reuse path builds the same matrices with a run-local sparse workspace.
Timing includes stamping, factorization, verification, history updates
and retaining node voltages and branch current maps. It excludes adaptive
step selection, parsing and output formatting.

The profile checks every sample for exact equality outside the timed block.
At 100, 512 and 1,024 unknowns the number of symbolic analyses falls from
48 to 1, with 48 numeric factorizations in both cases. The dense control
calls neither sparse routine. Separate tests cover adaptive grids, retries,
custom stamps, structural changes and all three integration methods.

## Release results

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
