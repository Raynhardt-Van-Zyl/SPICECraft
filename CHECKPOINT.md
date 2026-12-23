# SPICECraft engine checkpoint

Start here to continue engine work. Branch from `main`.

- The [roadmap](ROADMAP.md) gives the order of work, and the
  [tracker](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/31) links the open issues.
- [CONTRIBUTING.md](CONTRIBUTING.md) has the checks to run before a merge.
- [NGSPICE.md](NGSPICE.md) has the reference test totals and tolerances.
- [ANALYSES.md](ANALYSES.md) describes each analysis, the model assumptions and the limits.
- [benchmarks/README.md](benchmarks/README.md) has the performance studies.

The version number does not change with each merge. Record the Git commit with
every measurement.

## Check a fresh checkout

Use stable Rust and Python 3.8 or later.

```sh
git clone https://github.com/Raynhardt-Van-Zyl/SPICECraft.git
cd SPICECraft
cargo build --locked --release --bin spicecraft
target/release/spicecraft --strict spice-core/examples/sensor_charge.cir
target/release/spicecraft --strict spice-core/examples/rl_impedance.cir
target/release/spicecraft --strict spice-core/tests/dialect/v1/breakdown.cir
python3 scripts/check_examples.py target/release/spicecraft
python3 workflows/rc_lowpass/rc_lowpass.py --workers 4
python3 workflows/divider_yield/divider_yield.py --workers 4
python3 workflows/winding_study/winding_study.py --sweep-minimum
```

| Check | Expected result |
| --- | --- |
| [Sensor charge](spice-core/examples/sensor_charge.cir) | 2 mA peak, 1 mA and 1 V at 500 µs, 1 µC |
| [RL impedance](spice-core/examples/rl_impedance.cir) | 118.101 Ω at 1 kHz |
| [Reverse clamp](spice-core/tests/dialect/v1/breakdown.cir) | 5.041413 V |
| Bundled examples | All decks match in default and strict modes with 1 and 4 workers |
| [RC low-pass](workflows/rc_lowpass) | Cutoff at 159.126 Hz |
| [Divider study](workflows/divider_yield) | 723 of 1,024 trials at or below 5.1 V |
| [Winding study](workflows/winding_study), 20 ps minimum | 7.301 mV peak error, 231 accepted steps |
| Winding study, 0.1 ps minimum | 0.868 µV peak error, 2,123 accepted steps |

## Rules to keep when you change the engine

| Area | Keep | Test |
| --- | --- | --- |
| [Strict import](DIALECT.md) | Refuse what the engine cannot simulate. Name the line. | Add a deck to the matrix. Compare typed and text input. |
| [Sparse AC](benchmarks/ac_layout.md) | Build one plan per sweep of supported devices. Workers share the plan and the symbolic analysis. Each worker has its own numbers. Custom devices stay on the caller. | Compare fresh, compiled and parallel phasors and branch currents, including DC, where some entries disappear. |
| [Sparse LU](benchmarks/sparse_workers.md) | In the default build, sparse LU starts no threads of its own. | Run the [thread checks](spice-core/tests/sparse_worker_scope.rs). |
| [DC and transfer](ANALYSES.md#dc-operating-point-and-sweeps) | Reuse factors only when the matrix is unchanged. Restore the sources after a sweep. | Cold solves, singular circuits and restored sources. |
| [Transient](ANALYSES.md#transient-and-spectral-analyses) | A rejected step leaves the accepted history unchanged. | Energy, phase and [step counts](ANALYSES.md#transient-step-statistics). Run the [winding study](workflows/winding_study) with both polarities and the [switch study](benchmarks/switch_poles.md). |
| [Sparse transient reuse](benchmarks/transient_sparse.md) | Assemble every trial. Reuse a numeric factorization only for identical coefficient bits. | Rollback and scaled solves. |
| [Monte Carlo](ANALYSES.md#seeded-monte-carlo) | Draws, statistics and the first error follow input order. | Replay with 1, 2 and 4 workers. |
| [Temperature trials](benchmarks/temperature.md) | After a caller changes the circuit, runs use the changed circuit. | Compare with separate operating points at each temperature. |
| [Ordered outputs](ANALYSES.md#sweep-workers) | Rows stay in order. A visitor keeps the rows that it received before a stop or an error. | Long sweeps, early stop and failure order. |

The default build is the reference for results. The features that are off by
default are listed under [optional solvers](benchmarks/README.md#optional-solvers).

## Current directions

- Current is positive into the first terminal.
- In DC and transient analysis `I` has a sign.
- In AC, `I` and `IM` are magnitudes. `IR` is the signed real part that ngspice
  44.2 returns for `.MEAS AC I(...)`.
- To measure the current of a resistor, put a 0 V source in series.
