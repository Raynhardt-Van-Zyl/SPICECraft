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
