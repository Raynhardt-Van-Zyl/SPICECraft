# Block triangular AC experiment

A grounded voltage source can separate many loads even though all of
them touch the same rail. Its voltage constraint determines the rail
first. The load equations then have fixed inputs. Finally the rail
balance determines the source current. The experiment looks for this
ordering in the matrix without requiring special device names.

This experiment runs in tests only. The normal CLI uses the
[compiled AC plan](ac_layout.md) and ordinary numerical LU.

## Algorithm and checks

1. Find a perfect matching of equations to columns on the compiled
   structural pattern. A dependency runs from each stored column to the
   column matched to its equation. This handles off-diagonal voltage
   source constraints.
2. Group strongly connected components using an iterative Tarjan
   traversal. Assign each component to its earliest solve level.
   Within a level, blocks can proceed independently. Matching, component
   membership and levels are checked on all 65,536 four-by-four patterns
   and a 32,768-column chain with and without feedback.
3. Compile a local sparse structure for every multi-column block. At
   each frequency, factor those blocks once. Solve singletons by direct
   division. Collect results in block order before applying updates to
   later equations, so parallel scheduling cannot reorder additions.
4. Verify the reconstructed solution against every original equation.
   Reuse factors during refinement. A numerical failure or an inactive
   slot declines the experiment. At DC, cancellation or underflow, the
   ordinary compiled solver can instead factor the active pattern.

The RC tests reduce each ladder from its open end, including the node
shunts, and reconstruct every node voltage and the signed source current.
They exercise DC and three nonzero frequencies. The analytical and
ordinary solutions must agree within 2e−12 absolute plus 1e−9 relative.
Serial and parallel block results must agree exactly on the fixtures.
Other tests cover singular blocks, extreme pivots and interleaved columns.

## Reproduce

Run from the repository root at `a9a54ae` or this change.

```sh
cargo test --locked --lib sparse_solver::blocks
cargo test --locked --lib ac_plan::partition
cargo test --locked --lib rc_blocks_recover
cargo test --locked --release --lib profile_ac_partitions -- --ignored --nocapture --test-threads=1
```

The [profile](../spice-core/src/solver/mna/ac_plan/block_profile.rs)
uses one frequency per case and pre-existing private pools of one and
four workers. Each trial includes submitting to the pool, coefficient
updates, numerical work and residual verification. Setup measures
additional partition compilation on a pre-existing AC plan. Excluded
costs are parsing, DC bias, initial AC compilation, pool creation and
output. The experiment includes neither concurrent frequencies nor a
production dispatch decision. Run [the full amplifier comparison](fet_ac.md)
to measure a complete CLI sweep with ordinary solves.

The fixture names identify the two [mixed amplifier banks](fet_ac.py)
at 100 MHz and RC banks at 1 kHz. For example, `rc32x128` has 32 arms
of 128 sections sharing a voltage source. Each section has 1 kΩ series
resistance and 1 nF shunt capacitance. `rc1024` has 1,024 one-section
arms. The `tied` control uses a 1 mA current drive with a 1 kΩ shunt
and 16 arms of 64 sections. Its variable rail couples all 1,025 unknowns.

## Median times in microseconds

> **Measured before the worker change.** The measured code does not contain
> `42e1858`, which keeps sparse LU on the [calling thread](sparse_workers.md).
> Before it, one solve could use every thread of its pool. The `Whole 4` column
> therefore does not describe `main`. The pool for `Whole 1` had only one
> thread. Measure again if this work is resumed.

Linux x86-64, Intel Xeon Platinum 8573C, five logical CPUs available,
four-core CPU quota, rustc 1.100.1. Each process warms up, rotates
measurement order over 21 rounds and reports medians. The table gives
the median of three process medians. Each result is checked against
the existing solver outside the timed interval. The two worker counts
are shown for both the original matrix and the partitioned solve.

| Case | Unknowns | Levels | Blocks | Largest | Setup | Whole 1 | Whole 4 | Split 1 | Split 4 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| fet128 | 134 | 3 | 134 | 1 | 56.90 | 79.73 | 117.97 | 60.29 | 90.39 |
| fet256 | 262 | 3 | 262 | 1 | 101.53 | 616.56 | 1270.24 | 107.97 | 141.32 |
| rc1024 | 1026 | 3 | 1026 | 1 | 173.17 | 239.81 | 326.17 | 153.97 | 305.87 |
| rc128x8 | 1026 | 3 | 130 | 8 | 479.33 | 259.71 | 302.73 | 432.24 | 501.01 |
| rc32x128 | 4098 | 3 | 34 | 128 | 1169.18 | 937.79 | 1776.63 | 1089.57 | 1043.89 |
| rc8x512 | 4098 | 3 | 10 | 512 | 1085.32 | 926.87 | 1076.24 | 1026.67 | 993.77 |
| tied | 1025 | 1 | 1 | 1025 | 318.29 | 261.79 | 329.32 | 298.54 | 291.90 |

The largest amplifier bank benefited most. Serial block substitution
took about 108 µs versus 617 µs for the ordinary one-worker solve, with
about 102 µs of extra setup. Every block in that circuit is a singleton.
Four workers did not improve on serial substitution. On the same case,
the four-worker whole-matrix medians ranged from 1,053 to 1,394 µs.

Splitting the 128 short ladders cost more than the original solve at
either worker count. Some larger arms benefited from distributing work
compared with serial blocks, but none consistently beat the one-worker
whole-matrix solver. These results do not justify enabling general block
dispatch. The case with only single unknowns became the opt-in
[triangular solve](ac_scalar.md), which is measured on complete sweeps.
