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

## Subcircuits

Use `Xname pin1 pin2 definition` to instantiate a `.SUBCKT` definition. The pins bind in the
order declared by the definition. Instances can call other definitions, and the kernel prefixes
local device and node names with the instance path, such as `X1.Xfilter.mid`. Ground stays
shared across instances. The legacy top-level definition-first form creates scoped nodes for
its formal pins.

Behavioral sources in subcircuits can use constants and global `.PARAM` values. Assembly binds
`V(...)` and `I(...)` references to circuit names. Live voltage and current evaluation is
tracked in [issue #5](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/5).

See [CONTRIBUTING.md](CONTRIBUTING.md) for the issue and verification workflow, and
[ATTRIBUTION.md](ATTRIBUTION.md) for the kernel's source and licence.
