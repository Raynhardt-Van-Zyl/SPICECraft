# Temperature sweep scaling

[temperature.py](temperature.py) runs the strict CLI on fresh processes.
It checks complete one-, two- and four-worker CSV against the same
one-worker output, including order and formatting. The short smoke case
uses a repeated, nonmonotonic temperature list. The full grid runs from
−40 °C through 120 °C.

## Reproduce

Use Python 3.10 or newer. Both revisions here predate the change to
[thread scheduling inside sparse LU](sparse_workers.md), so the results
isolate the change to temperature scheduling. To measure a current checkout,
substitute its release executable in either command.

```sh
git worktree add --detach ../temp-before 84e50f65ad902c82e2ef3994cee0e793c5f80ca0
git worktree add --detach ../temp-after b520aeb0066f0fc42d24894b5f180b03f665150c
for dir in ../temp-before ../temp-after; do
  (cd "$dir" && cargo build --release --locked --bin spicecraft --target-dir target)
  python3 -B benchmarks/temperature.py "$dir/target/release/spicecraft" --smoke
  python3 -B benchmarks/temperature.py "$dir/target/release/spicecraft" --rounds 6
done
```

## Independent check

A 1 V source drives a 10 kΩ and 20 kΩ divider. The top resistor and each
diode load resistor scale by `1 + 0.0017 ΔT + 0.000002 ΔT²` from 20 °C.
The diode model instead uses a nominal temperature of 25 °C. At each
temperature the script computes saturation current and thermal voltage,
then bisects the crossing of the resistor load line with the diode and
node shunt current. The reference includes 1 pS to ground at each node.
Absolute limits are 1 pV on the supply and divider, 100 pV on diode nodes.

The [integration tests](../spice-core/tests/temperature_workers.rs) also
check signed zero, repeated and descending points, local models, circuit
edits and error ordering. An invalid grid is rejected before any solve.
Private trials may finish out of order. Only a complete sweep emits CSV.

## Measurements

Linux x86-64, Xeon Platinum 8573C, five logical CPUs available with a
four-core quota, rustc 1.100.1, Python 3.12.14. One warmup per worker
count precedes six timed rounds covering every worker order once.
Elapsed times include CLI startup, parsing, all DC solves and node CSV.
Each speedup is relative to one worker in the same build. MAD is the
median absolute deviation.

### Before parallel temperature trials

| Diodes | DC unknowns | Points | Workers | Median ms | MAD ms | Speedup |
|---:|---:|---:|---:|---:|---:|---:|
| 0 | 3 | 9 | 1 | 2.988 | 0.898 | 1.00× |
| 0 | 3 | 9 | 2 | 2.546 | 0.068 | 1.17× |
| 0 | 3 | 9 | 4 | 2.966 | 0.326 | 1.01× |
| 32 | 35 | 321 | 1 | 114.427 | 3.066 | 1.00× |
| 32 | 35 | 321 | 2 | 117.408 | 3.683 | 0.97× |
| 32 | 35 | 321 | 4 | 122.558 | 5.223 | 0.93× |
| 125 | 128 | 81 | 1 | 177.525 | 8.651 | 1.00× |
| 125 | 128 | 81 | 2 | 173.420 | 8.210 | 1.02× |
| 125 | 128 | 81 | 4 | 174.717 | 11.825 | 1.02× |

### Private temperature trials

| Diodes | DC unknowns | Points | Workers | Median ms | MAD ms | Speedup |
|---:|---:|---:|---:|---:|---:|---:|
| 0 | 3 | 9 | 1 | 2.844 | 0.341 | 1.00× |
| 0 | 3 | 9 | 2 | 2.852 | 0.243 | 1.00× |
| 0 | 3 | 9 | 4 | 3.875 | 0.668 | 0.73× |
| 32 | 35 | 321 | 1 | 117.049 | 3.570 | 1.00× |
| 32 | 35 | 321 | 2 | 74.306 | 2.320 | 1.58× |
| 32 | 35 | 321 | 4 | 52.049 | 3.569 | 2.25× |
| 125 | 128 | 81 | 1 | 174.536 | 6.309 | 1.00× |
| 125 | 128 | 81 | 2 | 106.007 | 4.779 | 1.65× |
| 125 | 128 | 81 | 4 | 70.174 | 5.011 | 2.49× |

With four workers the dense 35-unknown case took 52 ms and the sparse
128-unknown case took 70 ms. These are 2.25× and 2.49× faster than the
same build with one worker. Startup and private circuit assembly outweighed
the savings on the nine-point divider. Keep the default single worker on
small grids. For larger circuits measure both runtime and the extra memory
used by concurrent copies of the circuit and solver.
