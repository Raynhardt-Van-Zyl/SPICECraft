# Ordered AC and parameter sweeps

The [sparse worker study](sparse_workers.md) checks global and private
thread starts and measures dense coupling alongside independent loads.
The [first CPU measurements](baseline.md) are a historical record from
before AC layout reuse.
For the compiled path see [AC layout, solver phases and workspace](ac_layout.md).
The [opt-in triangular AC solver](ac_scalar.md) includes full CLI measurements
for independent and coupled stages and documents cross-build tolerances.
The [partition experiment](ac_partitions.md) measures independent solves within one frequency.
The [diode AC comparison](diode_ac.md) checks terminal phasors and signed
supply currents against an independent junction calculation.
The [JFET and MOS1 study](fet_ac.md) checks the gain of every amplifier
and the signed currents of all three shared voltage sources.
The [bipolar study](bjt_ac.md) checks common-emitter gains, charge
feedback and signed base and supply currents.
The [controlled-source study](controlled_ac.md) checks E, F, G and H
amplifier stages with reactive loads and forward current references.
The [behavioral study](behavioral_ac.md) implements the same amplifiers
with B expressions, DC offsets and signed current references.
The [temperature study](temperature.md) checks divider and diode bank
operating points at one, two and four workers.
The [probe comparison](#selected-ac-probes) checks output fidelity and
process memory on a long AC grid. The [DC source comparison](#dc-source-sweeps)
measures factor reuse. [Optional solvers](#optional-solvers) lists the
experiments and their present role.

Use Python 3.8 or later and a release build. From the repository root, run

```sh
cargo build --release --locked --bin spicecraft
python3 benchmarks/sweeps.py --smoke
python3 benchmarks/sweeps.py
```

Pass a different binary path as the positional argument if needed, e.g.
`python3 benchmarks/sweeps.py --smoke target/debug/spicecraft`.
Smoke mode runs each deck once with 1, 2 and 4 workers and checks correctness
without reporting timings. The full run writes a Markdown table to stdout.

| Deck | Circuit and sweep | Points | Smoke points |
|---|---|---:|---:|
| ac-small | One 1 kΩ, 1 nF RC section, 1–1025 Hz | 9 | 9 |
| ac-ladder | 128 cascaded RC sections, 1–1025 Hz | 1025 | 17 |
| param-diodes | 16 parallel resistor and diode branches, 100 Ω to 1.6 kΩ, 100–2148 mV drive | 2049 | 33 |

The AC sweeps use linear spacing and a 1 V drive. The small filter highlights
process and worker startup costs. Each `.STEP PARAM MV` trial solves a fresh
nonlinear DC bias with a shared diode model. The solver label follows the
[default configuration](../spice-core/src/solver/mna/config.rs). Each circuit
adds one source branch to the non-ground node count. At 100 or more unknowns
the default switches from dense to sparse LU.

The script times each `spicecraft --workers N -` process from launch through
CSV capture. This includes parsing, assembly, pool creation and output. It
checks the CSV outside the timed interval. After one warmup per worker count,
the script rotates the launch order over six rounds. MAD is the median
absolute deviation from each median. Speedup divides the one-worker median
by the median at the indicated worker count.

Every run must match the generated header, row widths, point count and exact
ordered sweep coordinates. All values must be finite. Every result must match
the first serial run within 1e−10 relative or 1e−12 absolute tolerance in
the reported units. Any failure suppresses the entire table and exits nonzero.

For comparisons use the same binary on an idle host. Keep the environment
lines with the table. Linux `cpu.max` gives the visible CPU quota and period
in microseconds, so `400000 100000` permits four CPUs on average. The local
`rustc` version describes the host and may differ from the build compiler.

## Optional solvers

The default build is the reference for results. The first three experiments are
Cargo features of `spice-core` and are off by default. The solvers can change the
last bits of a result, and the threads cost more time than they save. The last one
is not in any build of the program.

| Experiment | Present role | Measured so far |
| --- | --- | --- |
| [Triangular AC solve](ac_scalar.md), `experimental-ac-scalar` | For evaluation of circuits with many separate stages | Only the bank of 256 amplifiers gained clearly. The other cases ran at 0.88 to 1.27 times the speed of the ordinary solve. These data do not include a later change to the ordinary solve, so measure again before a decision. |
| [DC block solve](dc_batch.md), `experimental-dc-batch` | For evaluation of long linear sweeps over one source | 1.07 to 1.12 times faster with 256 unknowns |
| [Threads inside sparse LU](sparse_workers.md), `parallel-faer` | For comparison on large, densely coupled circuits. `--workers` does not limit these threads. | No gain in any measured circuit with 100 or more unknowns. The largest has 514. |
| [Block triangular AC solve](ac_partitions.md) | A record. The code runs only in tests, and a general version is not pursued. | Blocks of several unknowns often cost more than the ordinary solve. |

No decision has been made to add one of them to the default build or to remove
one.

## DC source sweeps

Use [dc_source.py](dc_source.py) to measure factor reuse in linear `.DC` source
sweeps. Every row must equal an independent operating point from the first
binary. No timings are published yet.

```sh
git worktree add --detach ../dc-before 4c8ee3b
git worktree add --detach ../dc-after 6174ce2
(cd ../dc-before && cargo build --release --locked --bin spicecraft --target-dir target)
(cd ../dc-after && cargo build --release --locked --bin spicecraft --target-dir target)
python3 -B benchmarks/dc_source.py ../dc-before/target/release/spicecraft ../dc-after/target/release/spicecraft
```

## Selected AC probes

Run these commands from the repository root after building the release CLI.
The script requires Python 3.10 or later.

```sh
python3 -B benchmarks/ac_stream.py target/release/spicecraft --workers 1
python3 -B benchmarks/ac_stream.py target/release/spicecraft --workers 4
```

The script compares the last node of a 128-unknown RC ladder from the
[compiled AC benchmark](ac_layout.md) over linear grids starting at 1 Hz
with 1 Hz spacing. The full CSV emits 127 magnitudes and 127 phases per
point. The selected run emits one magnitude and one phase. Magnitudes must
match exactly and phases must agree within 1e−14 rad after converting the
default CSV from degrees. A failed comparison stops the run.

These are single-run samples of the Linux CLI process's `VmHWM` in MiB,
read every 256 rows on a Xeon Platinum 8573C with Rust 1.100.1. Sampling
can miss a late allocation and includes solver state, threads and output
buffers. Platforms without the Linux process status file still run the
numerical comparison. The numbers exclude the Python reader.

| Points | Workers | Full CSV | Selected |
| ---: | ---: | ---: | ---: |
| 512 | 1 | 5.24 | 3.98 |
| 4,096 | 1 | 13.41 | 3.96 |
| 16,384 | 1 | 42.22 | 4.12 |
| 512 | 4 | 5.65 | 4.37 |
| 4,096 | 4 | 14.06 | 4.44 |
| 16,384 | 4 | 41.95 | 4.63 |

The streamed path retains one frequency per point and one batch of results.
Both paths solve for the whole circuit. Output volume differs substantially
between runs, so this comparison makes no claim about solver speed.

## Transient memory and current balance

The [switch study](switch_events.md) checks charge and discharge at a
known crossing and compares step counts and saved-sample errors.
The [fast-pole study](switch_poles.md) checks subsequent adaptive steps,
including overshoot and undershoot.
The [sparse transient comparison](transient_sparse.md) measures symbolic
reuse on RLC filters with changing step sizes and numeric LU reuse on
fixed grids. It includes a changing-coefficient control and checks
factorization counts.

Run `python3 -B benchmarks/transient_stream.py target/release/spicecraft`
after building the release CLI. A 1 V linear ramp drives a 1 kΩ, 10 nF
filter and 28 equal-resistance divider loads. Each run uses a 1 µs initial
step and maximum step. The steeper 1,024 µs ramp triggers shorter adaptive
steps, so use the actual sample count when comparing memory.

| Duration (µs) | Samples | Full CSV MiB | Two probes MiB |
| ---: | ---: | ---: | ---: |
| 1,024 | 4,093 | 4.66 | 3.49 |
| 8,192 | 8,193 | 5.87 | 3.50 |
| 32,768 | 32,769 | 12.81 | 3.48 |

These are single Linux runs on the same host and sampler used for the AC
comparison above. They cover a fixed circuit and one ramp. Long source event
lists, solver workspaces and client-side buffering have separate costs.

The script stores only the full run's timestamps and two voltages in a
temporary file for comparison. Selected timestamps and output voltages must
match exactly. The signed source current must balance the RC feed, all
divider loads and node shunts within 1 pA at every sample. At the ramp
endpoint of duration T the expected voltage is
`G × (1 − τ/T × (1 − exp(−T/τ)))`, with `G = 1/(1 + R × GMIN)` and
`τ = G × R × C`. The final voltage must agree within 1 nV.

## Seeded Monte Carlo

Run the checked Rust example from the repository root.

```sh
cargo run --release --locked -p spice-core --example monte_carlo_bench -- --smoke
cargo run --release --locked -p spice-core --example monte_carlo_bench
```

The study drives a series ladder of 1 kΩ resistors with a 1 mA current
source. It varies the source and resistors by ±5% using seed 42. The
4-node and 48-node ladders use dense LU. The 192-node ladder uses sparse
LU. Smoke mode checks seven trials per ladder without timing.

The example checks each serial voltage against an independent series
reduction with a 1 pS shunt at each node and a sequential SplitMix64
stream. Relative error must be at most 1e−10. Every subsequent run must
reproduce all voltage bits and summary statistics. A separate divider
exercise verifies that competing failures return the first invalid draw.

One prepared session per worker count keeps parsing, assembly of the
nominal circuit and pool creation outside the timed region. The timer
includes the complete seeded API call with trial setup, all DC solves
and statistics. After one warmup per session, six rounds rotate through
1, 2 and 4 workers. MAD is the median absolute deviation from each median.
Speedup divides the serial median by the indicated median. There are no
timing thresholds.
