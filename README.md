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

Real DC matrix solves check the residual of each stamped equation. If the first solve fails
factorization or verification, the kernel can retry with exact power-of-two row scaling. A
solution must pass verification against the original equations. If it cannot be verified,
the solver returns an error, with the failing equation identified for a large residual.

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
terms, such as `V(in)*V(in)`, report an error. AC, transient, and parameter sweeps report an
error when a circuit uses live references.

See [CONTRIBUTING.md](CONTRIBUTING.md) for the issue and verification workflow, and
[ATTRIBUTION.md](ATTRIBUTION.md) for the kernel's source and licence.
