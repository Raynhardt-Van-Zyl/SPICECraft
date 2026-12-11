# SPICECraft

A standalone SPICE simulation kernel written in Rust.

The `spice-core` crate parses SPICE-style netlists, assembles executable circuits, and runs
analyses including DC operating point, AC frequency response, and transient simulation. Rust
clients can use `spice_core::engine::SimulationSession` to load a netlist, run an analysis, and
read named circuit values. The API is pre-alpha and may change.

## Run the examples

From the repository root with a stable Rust toolchain:

```sh
cargo run --locked -p spice-core --example dc_operating_point
cargo run --locked -p spice-core --example ac_response
cargo run --locked -p spice-core --example transient_step
cargo test --locked --workspace
```

The DC example simulates a resistive divider and reports `v(out): 5.000000 V`. The examples are
under [spice-core/examples](spice-core/examples).

Real DC matrix solves check the residual of each stamped equation. If factorization produces
a finite solution that fails this check, the kernel can retry with exact power-of-two row
scaling. A solution must pass against the original equations. A large residual identifies
the failing equation in the solver error.

## Subcircuits

Use `Xname pin1 pin2 definition` to instantiate a `.SUBCKT` definition. The pins bind in the
order declared by the definition. Instances can call other definitions, and the kernel prefixes
local device and node names with the instance path, such as `X1.Xfilter.mid`. Ground stays
shared across instances. The legacy top-level definition-first form creates scoped nodes for
its formal pins.

Behavioral sources can use constants, global `.PARAM` values, and affine voltage and current
references in DC operating points and source sweeps. For example, `BGAIN out 0 V={2*V(in)}`
drives `out` to twice the voltage at `in`. `V(a,b)` is the voltage at `a` minus the voltage
at `b`. `I(source)` uses the signed branch current of an independent voltage source,
inductor, or behavioral voltage source with live references. Subcircuits bind these references
to their instance-local nodes and branches. Expressions with products of two circuit-dependent
terms, such as `V(in)*V(in)`, report an error. AC and transient analyses report an error
when a circuit uses live references.

## DC parameter sweeps

Use a global `.PARAM` and a `.STEP PARAM` directive with a start, stop, and increment.
`SimulationSession::from_netlist` retains the operands, and `AnalysisRequest::Infer` runs the
parameter sweep when the deck specifies DC operating-point analysis. Each sample assembles a
scratch circuit. The session keeps its original circuit and nominal parameters.

```spice
.PARAM RVAL=1k
V1 in 0 10
RUP in out {RVAL}
RDOWN out 0 1k
.STEP PARAM RVAL 1k 3.5k 1k
```

The example samples 1, 2, and 3 kΩ. An increment sweep includes the stop only when it lies
on the authored decimal grid. The kernel rejects grids above 1,000,000 samples and grids
whose samples cannot advance at floating-point precision. Rust callers can also use
`parser::parse_prepared_netlist` with `ParamSweepAnalysis::sweep_prepared` for a fixed count
or `ParamSweepAnalysis::sweep_step` with `ParameterStep::from_literals` for an explicit
increment. The supported devices are
top-level R/C/L elements, literal DC voltage and current supplies, and behavioral `V=` and
`I=` expressions. Derived globals, models, subcircuits, and unsupported directives or
dependencies produce a sweep error before the first sample.

See [CONTRIBUTING.md](CONTRIBUTING.md) for the issue and verification workflow, and
[ATTRIBUTION.md](ATTRIBUTION.md) for the kernel's source and licence.
