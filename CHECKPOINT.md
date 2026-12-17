# SPICECraft engine checkpoint

The [v0.0.1 release](https://github.com/Raynhardt-Van-Zyl/SPICECraft/releases/tag/v0.0.1)
includes the branch-current measurements milestone. The verification baseline
below was recorded at [5607cdc](https://github.com/Raynhardt-Van-Zyl/SPICECraft/commit/5607cdc7868cc84a9961601ff09570b938061a32)
on `work/kernel-reliability`. Continue from `main` or check out the `v0.0.1`
tag to reproduce the release exactly.

## Resume from a fresh checkout

```sh
git clone --branch main https://github.com/Raynhardt-Van-Zyl/SPICECraft.git
cd SPICECraft
git merge-base --is-ancestor 5607cdc7868cc84a9961601ff09570b938061a32 HEAD
git status -sb
cargo run --locked --quiet --bin spicecraft -- spice-core/examples/sensor_charge.cir
```

In an existing checkout, inspect local changes and any newer commits first.
The sensor example should return 2 mA peak, 500 µs at 1 mA, 1 V at that
crossing and 1 µC total charge. The [RL example](spice-core/examples/rl_impedance.cir)
should return 118.101 Ω at 1 kHz.

## Where the work stands

- The Rust workspace contains the standalone engine in `spice-core`. Read
  [CONTRIBUTING.md](CONTRIBUTING.md) for checks and [ANALYSES.md](ANALYSES.md)
  for supported analyses, model assumptions and limits.
- Recent work covered solver refinement, nonlinear startup and stored
  charge, temperature and parameter sweeps, JFET bias, MOS1 junctions,
  differential and current transfer and sensitivity reports.
- The last four engine commits added and verified `.MEAS` current probes.
  [Report dispatch](spice-core/src/engine/reports.rs) runs one analysis.
  [BranchTraces](spice-core/src/analysis/measure/branches.rs) retains requested
  branches at accepted DC and transient samples. Plain DC and transient
  result structs still carry only voltages and coordinates. AC results
  already include named complex currents.
- Current is positive into the first terminal. DC and transient `I` are
  signed. In AC, `I` and `IM` return magnitude. Use `IR` for the signed real
  component that ngspice 44.2 returns for plain `.MEAS AC I(...)`.
  For a resistor, insert a zero-volt sensor in series.

## Suggested first task when development resumes

**Resolve finite PULSE edges in reactive transient simulations.** The
following deck reproduces a numerical discrepancy on the tested revision.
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

| Gate drive over the simulated interval | Drain voltage at 2 µs |
| --- | ---: |
| PULSE as written | 2.49999991 V |
| Replace only the waveform with `PWL(0 0 1u 0 2u 2)` | 4.16666213 V |
| Analytical MOS1 saturation result ignoring the tiny node shunt | 4.16666667 V |

The transistor conducts during the last 0.5 µs of the ramp. Its overdrive
rises linearly from 0 to 1 V. Integrating `Id = (KP × W/L) × Vov² / 2`
gives 83.3333 pC. Removing that charge from 100 pF lowers the drain by
0.833333 V. Both source descriptions should converge to this result.

1. Add a regression test comparing both waveforms with the analytical
   result at the original coarse step. Use a fine maximum step as a control.
2. Inspect `SourceEvents::schedule_pwl`, `schedule_jumps` and `ramp_limit`
   in [transient.rs](spice-core/src/analysis/transient.rs). A likely cause
   is that a finite pulse ramp can be crossed in one step. Investigate
   sharing the PWL step bound for non-flat pulse rise and fall intervals.
3. Use `PulseClock::edges` in [waveform.rs](spice-core/src/circuit/elements/waveform.rs)
   to find intervals before clipping to the simulation window. The filtered
   breakpoint list can omit time zero and edges after the stop time.
4. Cover rising and falling edges, zero delay, partial and repeated cycles,
   both transistor polarities and ideal jumps. Preserve the retry and step
   budgets. Compare with a fine-step ngspice transient.

A separate limitation concerns scalar and time-only behavioral voltage
sources. Transient analysis exposes their signed branch currents, while DC
and AC use an unnamed equivalent. See [behavioral stamps](spice-core/src/solver/mna/behavioral.rs).
Keep the 1 µΩ series resistance if investigating this later.

## Verification baseline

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
RUSTDOCFLAGS='-D warnings' cargo doc --locked --no-deps --workspace
cargo test --locked --test ngspice_reference -- --ignored --nocapture --test-threads=1
for example in dc_operating_point diode_temperature ac_response transient_step
do
    cargo run --locked --quiet --example "$example"
done
cargo build --locked --release --bin spicecraft
for deck in spice-core/examples/*.cir
do
    "${CARGO_TARGET_DIR:-target}/release/spicecraft" "$deck" > /dev/null
done
```
