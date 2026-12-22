# SPICECraft engine checkpoint

The [integration preview](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/70)
contains the combined engine work. Use it to continue development.
The [roadmap tracker](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/31)
links each review and milestone. The [v0.0.1 tag](https://github.com/Raynhardt-Van-Zyl/SPICECraft/releases/tag/v0.0.1)
reproduces the earlier release. The crate version still reads 0.0.1 on
the preview, so record the Git commit with any measurement.

## Resume from a fresh checkout

```sh
git clone --branch integration/roadmap-preview https://github.com/Raynhardt-Van-Zyl/SPICECraft.git
cd SPICECraft
git status -sb
git log -8 --oneline --first-parent
git rev-parse HEAD
cargo build --locked --release --bin spicecraft
target/release/spicecraft --strict --workers 4 spice-core/examples/sensor_charge.cir
python3 benchmarks/sweeps.py --smoke
python3 workflows/rc_lowpass/rc_lowpass.py --workers 4 --svg target/rc-lowpass.svg
python3 workflows/divider_yield/divider_yield.py --workers 4
python3 workflows/winding_study/winding_study.py --sweep-minimum
```

In an existing checkout, inspect local changes and any newer commits first.
The sensor example should return 2 mA peak, 500 µs at 1 mA, 1 V at that
crossing and 1 µC total charge. The [RL example](spice-core/examples/rl_impedance.cir)
should return 118.101 Ω at 1 kHz. The seeded [divider study](workflows/divider_yield)
should count 723 of 1,024 trials at or below 5.1 V.

## Verified integration checkpoint

At [f97a2da](https://github.com/Raynhardt-Van-Zyl/SPICECraft/tree/f97a2da55cb575bf7a1b559e531eec666e52d06c)
the preview includes the engine work through
[#118](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/118).
The local run passed 1,473 ordinary checks including doctests and
132 ngspice tests with 2,864 scalar comparisons. The 31 bundled decks
produced identical CSV under default settings, strict serial execution
and strict execution with four workers. The Python RC client reproduced
the [checked response plot](workflows/rc_lowpass/response.svg) with one
and four workers. The seeded divider replay checked each voltage and
yield decision. See [NGSPICE.md](NGSPICE.md) for current reference totals.

The preview includes the [diode breakdown model](ANALYSES.md#reverse-diode-breakdown).
Check the original 10 V input with the command below. The nominal output
is 5.041413 V. The [independent device probes](benchmarks/diode_breakdown.md)
also cover a separate 5.1 V clamp, temperature, series resistance and
derivatives. The avalanche noise model remains unqualified.

```sh
target/release/spicecraft --strict spice-core/tests/dialect/v1/breakdown.cir
```

For a coupled winding startup check, run the
[step statistics example](README.md#inspect-transient-step-counts). Expect
2,099 accepted intervals, ten rejections and 20 extra solves with
`startup_at_minimum=true`. The flag means that the first accepted step
skipped an error estimate at the lower bound. For the much tighter
`k=0.9999` case the [waveform comparison](benchmarks/passive_mutual.md)
shows why the minimum can dominate the error. In the [2 µs study](workflows/winding_study)
the 20 ps minimum gave 7.301 mV peak error. With `--tran-min-step 1e-13`,
the same 20 ns step request gave 0.868 µV and 2,123 accepted intervals.
Check both coupling polarities. The errors apply at saved samples only.

The compiled sparse layout includes [JFET and MOS1](benchmarks/fet_ac.md),
[BJTs](benchmarks/bjt_ac.md), [linear controlled sources](benchmarks/controlled_ac.md)
and [affine behavioral sources](benchmarks/behavioral_ac.md). The
[block triangular experiment](benchmarks/ac_partitions.md) remains
test-only. With the opt-in [scalar feature](benchmarks/ac_scalar.md),
a fully triangular system can skip numerical LU after checking the
pivots and the solved equations. The 256-stage amplifier benefited at one
worker. Smaller circuits showed mixed results. The feature can change the
last bits. Keep the default build as the reference and check every phasor
with `--compare-phasors` for that experiment.

In the standalone build [sparse LU](benchmarks/sparse_workers.md) now stays
on the caller or assigned worker. Use `parallel-faer` to evaluate internal
parallelism on high-fill systems. [Temperature trials](benchmarks/temperature.md)
can run on the private pool when the prepared circuit is unchanged. After
mutable access, check that runs reflect the live circuit. The ngspice suite
compares a repeated hot and cold diode sequence against independent operating
points with separate nominal temperatures for the feed resistor and diode.

The following checks exercise optional solvers, temperature trials and local
model scope, then compare the original and compiled diode plans. Use a
separate baseline binary as described in the
[diode benchmark](benchmarks/diode_ac.md).

```sh
cargo test --locked --features experimental-dc-batch --test integration_dc_source_reuse
cargo test --locked --features experimental-ac-scalar --lib --test compiled_fet_ac --test compiled_diode_ac \
  --test compiled_bjt_ac --test compiled_controlled_ac --test compiled_behavioral_ac
cargo test --locked --test sparse_worker_scope --test temperature_workers
python3 -B benchmarks/temperature.py --smoke target/release/spicecraft
python3 -B -m unittest discover -s benchmarks -p test_ac_compare.py
target/release/spicecraft --strict spice-core/tests/dialect/v1/local-shadow.cir
python3 -B benchmarks/diode_ac.py --baseline ../ac-before/target/release/spicecraft \
  --candidate target/release/spicecraft --pairs 2
```

To isolate an experiment in an existing clone, start with a clean worktree.

```sh
git fetch origin
git worktree add -b experiment/my-change ../spicecraft-experiment origin/integration/roadmap-preview
cd ../spicecraft-experiment
git log --first-parent --oneline -8
```

### What to check when extending the preview

| Area | Current boundary | Next evidence |
| --- | --- | --- |
| [Strict import](DIALECT.md) | Opt in with `--strict`. The versioned matrix covers local model shadowing, binding and wrong-type rejection. | Add a runnable deck to the matrix when changing model or hierarchy behavior. Compare typed and text input. |
| [Sparse AC](benchmarks/ac_layout.md) | The caller builds a plan once for eligible circuits including [biased diodes](benchmarks/diode_ac.md). Workers share columns and symbolic analysis, with private numeric state. Custom stamps stay on the caller. | Compare fresh, compiled and parallel phasors and branch currents, including DC where active entries disappear. Extend the checked factor fill replay to meshes and different sparse orderings. |
| [DC and transfer](ANALYSES.md#dc-operating-point-and-sweeps) | Reuse factors only when the matrix stays fixed. [Block solves](benchmarks/dc_batch.md) remain opt-in. The [real residual](benchmarks/real_residual.md) uses a guarded single pass and falls back for extreme exponents. | Keep cold-solve, singularity and source-restoration tests alongside optimizations. |
| [Transient integration](ANALYSES.md#transient-and-spectral-analyses) | Adaptive UIC startup checks eligible passive networks including [winding pairs](benchmarks/passive_mutual.md). [Step counts](ANALYSES.md#transient-step-statistics) expose private work and rejection. | Compare [minimum step refinements](workflows/winding_study) and extend coverage to stiff switching. Keep exact phase, energy and step count comparisons. |
| [Sparse transient reuse](benchmarks/transient_sparse.md) | Stamp every trial. Reuse numeric LU only for identical coordinates and coefficient bits. | Measure the cost of comparing changed matrices. Check rollback, scaled solves and peak live factors. |
| [Seeded Monte Carlo](ANALYSES.md#seeded-monte-carlo) | Prepared sessions reuse private circuits per worker job. Draws, summary statistics and earliest errors follow input order. | Check replay when adding device types, distributions or a different scheduler. Preserve unsigned seed precision and signed voltage thresholds. |
| [Ordered outputs](ANALYSES.md#sweep-workers) | AC and transient visitors can stop early. Previous callbacks remain observable on cancellation or error. | Check long sweeps for memory growth, partial output and deterministic failure order. |

The preview includes merge-specific wiring in
[adeaf61](https://github.com/Raynhardt-Van-Zyl/SPICECraft/commit/adeaf61)
and [f875108](https://github.com/Raynhardt-Van-Zyl/SPICECraft/commit/f875108).
When porting the solver changes separately, preserve both per-slot sparse
reuse and shared immutable AC plans. Recheck the combined branch before
publishing performance numbers.

## Release baseline and measurement conventions

- The Rust workspace contains the standalone engine in `spice-core`. Read
  [CONTRIBUTING.md](CONTRIBUTING.md) for checks and [ANALYSES.md](ANALYSES.md)
  for supported analyses, model assumptions and limits.
- Recent work covered solver refinement, nonlinear startup and stored
  charge, temperature and parameter sweeps, JFET bias, MOS1 junctions,
  differential and current transfer and sensitivity reports.
- The v0.0.1 release included `.MEAS` current probes.
  [Report dispatch](spice-core/src/engine/reports.rs) runs one analysis.
  [BranchTraces](spice-core/src/analysis/measure/branches.rs) retains requested
  branches at accepted DC and transient samples. Plain DC and transient
  result structs still carry only voltages and coordinates. AC results
  already include named complex currents.
- Current is positive into the first terminal. DC and transient `I` are
  signed. In AC, `I` and `IM` return magnitude. Use `IR` for the signed real
  component that ngspice 44.2 returns for plain `.MEAS AC I(...)`.
  For a resistor, insert a zero-volt sensor in series.

## Finite pulse regression in v0.0.1

The following deck reproduces a numerical discrepancy in the released
v0.0.1 engine. The [regression tests](spice-core/tests/integration_pulse_ramps.rs)
cover the fix for [#32](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/32).
With finite pulse ramps resolved, both drives now give 4.16666213 V.
Run from the workspace root with the default integration settings.

```sh
cargo run --locked --quiet --release --bin spicecraft -- - <<'SPICE'
* Finite gate ramp
VG g 0 PULSE(0 2 1u 1u 1u 2u 10u)
C1 d 0 100p
M1 d g 0 0 nm W=10u L=1u
.model nm NMOS(LEVEL=1 KP=100u VTO=1 LAMBDA=0 IS=0)
.IC V(d)=5
.tran 1u 2u
.meas tran drain_v FIND V(d) AT=2u
.end
SPICE
```

| Gate drive over the simulated interval | v0.0.1 drain voltage at 2 µs |
| --- | ---: |
| PULSE as written | 2.49999991 V |
| Replace only the waveform with `PWL(0 0 1u 0 2u 2)` | 4.16666213 V |
| Analytical MOS1 saturation result ignoring the tiny node shunt | 4.16666667 V |

The transistor conducts during the last 0.5 µs of the ramp. Its overdrive
rises linearly from 0 to 1 V. Integrating `Id = (KP × W/L) × Vov² / 2`
gives 83.3333 pC. Removing that charge from 100 pF lowers the drain by
0.833333 V. Both source descriptions should converge to this result.

The [waveform clock](spice-core/src/circuit/elements/waveform.rs)
now emits ramp intervals before filtering individual breakpoints. In
reactive circuits the [transient controller](spice-core/src/analysis/transient.rs)
limits the first step inside each visible ramp, including both immediate
and delayed transitions. The optional ngspice comparison uses a 1 ns step
limit for its independent reference.

See [the roadmap tracker](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/31)
for current work and remaining qualification criteria.

The [behavioral stamps](spice-core/src/solver/mna/behavioral.rs) retain
the 1 µΩ series resistance of a scalar voltage source and expose its
signed current in DC and transient analysis. AC supports the branch
for stationary expressions. Time-only sources keep their passive AC stamp.

## Reproduce the checks

At `5607cdc`, 1,160 regular tests, 120 ngspice tests covering 2,772 scalar
comparisons and 31 release CLI decks passed. Formatting, strict Clippy,
documentation checks and four Rust examples also passed. Use stable Rust
and ngspice 44.2 on Linux to reproduce the reference checks. Set `NGSPICE`
to the executable path if it is outside `PATH`. See [NGSPICE.md](NGSPICE.md)
for tolerances and version differences.

```sh
set -e
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace --all-targets --no-fail-fast
cargo test --locked --workspace --doc
cargo run --locked --quiet --example monte_carlo_bench -- --smoke
RUSTDOCFLAGS='-D warnings' cargo doc --locked --no-deps --workspace
log="${CARGO_TARGET_DIR:-target}/reference.log"
cargo test --locked --test ngspice_reference -- --ignored --nocapture --test-threads=1 > "$log" 2>&1
python3 scripts/reference_counts.py "$log"
for example in dc_operating_point diode_temperature ac_response transient_step
do
    cargo run --locked --quiet --example "$example"
done
cargo build --locked --release --bin spicecraft
binary="${CARGO_TARGET_DIR:-target}/release/spicecraft"
python3 scripts/check_examples.py "$binary"
python3 benchmarks/sweeps.py --smoke "$binary"
python3 -B -m unittest discover -s workflows/rc_lowpass
python3 workflows/rc_lowpass/rc_lowpass.py --binary "$binary" --workers 4
```
