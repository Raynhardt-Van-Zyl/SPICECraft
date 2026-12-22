# Real residual verification

Run the [opt-in comparison](../spice-core/src/solver/mna/real_residual/real_parity.rs)
from the repository root.

```sh
cargo test --release --locked -p spice-core --lib profile_real_residual -- --ignored --nocapture --test-threads=1
```

The benchmark measures repeated checks of a candidate solution against
the same original equations. It includes row allocation, accumulation and
the acceptance test. Stamping, factorization, solves and output are outside
the timed region. The two paths traverse the same sparse entries in the
same order. Before timing, the test compares the exponent, sum, compensation
and absolute magnitude of every row bit for bit.

The DC ladder has 1 mS links with unit voltages imposed at both ends. The
transient example adds 17 mS of companion conductance and 17 mA of history
current per node. The fallback case adds the smallest positive subnormal
current to the middle DC node. These six cases check the all-ones solution.

## Observations

Each timing covers 131,072 checked rows per path. The benchmark alternates
which path runs first and reports medians over seven rounds. A Linux x86-64
Xeon Platinum 8573C container with rustc 1.100.1 produced these observations.

| Case | Unknowns | Two passes (ns/row) | Guarded path (ns/row) | Ratio |
| --- | ---: | ---: | ---: | ---: |
| DC | 8 | 38.90 | 24.41 | 1.59× |
| DC | 128 | 39.84 | 23.76 | 1.68× |
| DC | 2,048 | 44.97 | 24.56 | 1.83× |
| Transient | 128 | 42.46 | 23.42 | 1.81× |
| Transient | 2,048 | 48.54 | 25.30 | 1.92× |
| Subnormal fallback | 128 | 39.11 | 43.65 | 0.90× |

Timings vary with hardware, load and the sparse table's iteration order.
The ratio applies only to residual checking. The share of total simulation
time spent checking solutions depends on the circuit and solver.

## Reverse-biased diode

An ordinary supply voltage can produce an extreme matrix entry. This test
drives a chain of 2,046 resistors of 1 kΩ each from `n0` to ground.
A parallel branch places a reverse-biased diode in series with a 1 kΩ load.

```spice
Vrail n0 0 3.3
Rload low 0 1k
D1 low n0 DM
.model DM D(IS=1e-14)
```

The engine solves the operating point and stamps the linearized system
before timing. The 2,048 unknowns include the voltage source current.
Neither diode terminal is ground, so the two off-diagonal entries retain
the diode's small-signal conductance. Its magnitude is about 6.26 × 10⁻³⁰ S
at 1 V and 1.50 × 10⁻⁶⁸ S at 3.3 V. The [first version of this
benchmark](https://github.com/Raynhardt-Van-Zyl/SPICECraft/blob/0e331e7cb1a9919fa7de4aa633006ac00146a1b3/benchmarks/real_residual.md)
found that the 3.3 V case triggered a full restart of verification, taking
about 22% longer at the median than the original two-pass check. That
version measured a 1.93× gain at 1 V.

The current version checks the exponent of each product and the spread
in scale across the system. It keeps the 1 V, 3.3 V and 10 V cases in one
pass. At 16 V, the tiny but representable diode terms still trigger a
restart. This is a tradeoff. The added range checks have a cost even at
1 V, and very small conductances can still make verification slower.

Run with `taskset -c 2` before the command above to pin the harness to
logical CPU 2 on Linux. The four voltages share the same traversal order
within each of 31 independently keyed sparse maps. The harness rotates
the starting voltage. It checks all row fields bit for bit before timing.
The ratios divide the two-pass median by the guarded median **within
each map** before taking percentiles. Each median covers seven rounds.

| Rail | Two passes (median ns/row) | Guarded (median ns/row) | Ratio p10 | Ratio p50 | Ratio p90 | Repeat p50 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 V | 44.960 | 24.944 | 1.724× | 1.787× | 1.901× | 1.798× |
| 3.3 V | 44.587 | 24.538 | 1.715× | 1.817× | 1.932× | 1.814× |
| 10 V | 45.495 | 25.187 | 1.728× | 1.827× | 1.932× | 1.798× |
| 16 V | 44.668 | 56.929 | 0.732× | 0.829× | 0.930× | 0.846× |

At 16 V the first extreme conductance appeared after 4.9%, 32.5% and
69.4% of entries at the 10th, 50th and 90th percentiles. The repeat used
31 fresh traversal orders. The timing excludes solving and file I/O.

## Numerical scope

The one-pass algorithm requires finite solutions and right-hand sides
whose nonzero values have binary exponents from −400 through 400.
Each nonzero matrix product must have normal operands and an exponent
sum `e` from −900 through 400. Its rounded value is a multiple of
`2^(e−52)`. Treat −400 as a conservative lower bound for the right-hand
side exponents and take the minimum of that bound and all product
exponent sums. Call this minimum `low`.

The original check divides each contribution by the power of two given
by its row's maximum exponent `high`. The one-pass algorithm defers that
division until it has accumulated the sum, compensation and absolute
magnitude in the same order. It requires `high − low ≤ 970` in every
row. Even cancellation to one increment then leaves at least
`2^(low−52−high) ≥ 2^(−1022)`, the smallest normal binary64 value.
The power-of-two scaling therefore preserves the intermediate rounding.
A test reaches this exact boundary and compares all fields.

Out-of-range or invalid inputs return to the full-range calculation. The
acceptance tolerance, original error diagnostics and sorted refinement
pass are unchanged.
