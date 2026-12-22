# Contributing

SPICECraft owns the simulation kernel. Changes to netlist interpretation, executable circuit
assembly, solver behavior, and analysis results belong in `spice-core` so Rust callers share the
same behavior.

Open a GitHub issue describing the expected change and link it in a focused pull request with
`Closes #<issue>`. Include a test at the boundary you changed. When numerical behavior changes,
give the expected result and how you derived it. Have the pull request independently reviewed
and keep CI green before merging.

Use stable Rust for the kernel and Python 3 for the examples. The
[engine checkpoint](CHECKPOINT.md) covers the state of `main`, external
reference checks and commands for reproducing the performance tests.

```sh
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace --all-targets
cargo test --locked --workspace --doc
python3 scripts/check_examples.py "${CARGO_TARGET_DIR:-target}/debug/spicecraft"
python3 benchmarks/sweeps.py --smoke "${CARGO_TARGET_DIR:-target}/debug/spicecraft"
```

Contributions are distributed under the [MIT License](LICENSE). Record the source and licence
of any third-party code or fixtures included in a contribution.
