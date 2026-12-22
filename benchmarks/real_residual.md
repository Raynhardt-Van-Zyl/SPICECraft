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
current to the middle DC node. All examples check the all-ones solution.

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

## Numerical scope

When all nonzero operands have binary exponents from −200 through 200,
the verifier accumulates each row in one matrix pass. It applies the
same exact power-of-two normalization to the final sum, compensation and
magnitude. Even cancellation down to a single 2⁻⁴⁵² increment remains normal
after the largest downward shift of 400 bits. The acceptance tolerance,
order of accumulation and sorted refinement pass are unchanged.

Out-of-range operands trigger the original two-pass calculation. This
repeats some work, especially when the first extreme value occurs late
in the matrix. The table shows the cost for a subnormal right-hand side.
