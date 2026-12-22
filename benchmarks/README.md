# Ordered AC and parameter sweeps

The [first CPU measurements](baseline.md) include wins and regressions.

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
