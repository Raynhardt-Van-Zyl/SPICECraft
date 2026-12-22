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
| DC | 8 | 39.26 | 20.71 | 1.90× |
| DC | 128 | 40.51 | 20.29 | 2.00× |
| DC | 2,048 | 50.73 | 27.74 | 1.83× |
| Transient | 128 | 46.72 | 20.44 | 2.29× |
| Transient | 2,048 | 54.11 | 24.56 | 2.20× |
| Subnormal fallback | 128 | 39.65 | 43.17 | 0.92× |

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
at 1 V and 1.50 × 10⁻⁶⁸ S at 3.3 V. Only the latter triggers the fallback.

The benchmark uses 31 independently keyed sparse maps. Each pair of
voltages shares one traversal order. The benchmark alternates which
voltage goes first. The table gives percentiles across the 31 seven-round
medians from a run pinned to one CPU on the same machine. Ratios divide
the two-pass median by the guarded median **within each map** before
taking percentiles.

| Rail | Statistic | p10 | p50 | p90 |
| --- | --- | ---: | ---: | ---: |
| 1 V | Two passes (ns/row) | 42.355 | 43.952 | 46.555 |
| 1 V | Guarded (ns/row) | 21.793 | 22.510 | 25.106 |
| 1 V | Ratio | 1.812× | 1.930× | 2.040× |
| 3.3 V | Two passes (ns/row) | 43.197 | 44.736 | 47.513 |
| 3.3 V | Guarded (ns/row) | 49.596 | 54.210 | 63.297 |
| 3.3 V | Ratio | 0.709× | 0.823× | 0.925× |
| 3.3 V | Entries before first outlier (%) | 2.573 | 31.151 | 66.846 |

At 3.3 V, the guarded verifier took about 22% longer at the median.
A repeat with 31 fresh map orders yielded median ratios of 1.926× at
1 V and 0.823× at 3.3 V. These figures measure residual verification alone.

## Numerical scope

When all nonzero operands have binary exponents from −200 through 200,
the verifier accumulates each row in one matrix pass. It applies the
same exact power-of-two normalization to the final sum, compensation and
magnitude. Even cancellation down to a single 2⁻⁴⁵² increment remains normal
after the largest downward shift of 400 bits. The acceptance tolerance,
order of accumulation and sorted refinement pass are unchanged.

Out-of-range operands trigger the original two-pass calculation. This
repeats some work, especially when the first extreme value occurs late
in the matrix.
