# Experimental sparse DC block solves

A fixed linear sweep can reuse one sparse LU for every point. The opt-in
`experimental-dc-batch` feature also gives the triangular solver up to
eight right-hand sides at once. It runs on the calling thread. This is a
test of locality and vectorization within a solve.

A single-axis source sweep must pass the existing independent V, I and R
checks, select the sparse backend, have multiple samples and request no
branch recorder. Replaying each current injection in stamp order preserves
small offsets. The first solve initializes the factor, so the first block
has at most seven further drives. Other blocks have at most eight. Extra
storage for drives, solved columns and the dense block scales with the
number of unknowns times this fixed width. The result still owns the full
voltage sweep.

The solver checks each candidate in input order against the original
equations. A failed check resumes the ordinary scalar solve with that drive.
It also solves a group sequentially when a drive is malformed or the
factor must be rebuilt. Recording callbacks stay sequential and can stop
before any later trial.

## Reproduce

Build both executables from the same checkout. The script uses only the
Python standard library.

```sh
cargo build --release --locked --bin spicecraft
cp target/release/spicecraft target/release/spicecraft-scalar
cargo build --release --locked --bin spicecraft --features experimental-dc-batch
python3 -B benchmarks/dc_batch.py --pairs 20 \
  --baseline target/release/spicecraft-scalar --candidate target/release/spicecraft
cargo test --locked --features experimental-dc-batch --lib fixed_dc_batch
cargo test --locked --features experimental-dc-batch --test integration_dc_source_reuse
```

The [harness](dc_batch.py) constructs resistor ladders with a fixed current
offset and a current source between two nodes. Both signed sweeps cross
zero. Each uses 259 points so the final block has three columns. Every
node is compared with the solution of the ladder recurrence, including the
1 pS shunt at each node. The comparison also requires byte-identical CSV
in every run. The timer includes process launch, strict import, solving,
CSV serialization and pipe reads. It excludes Python validation.

## Results and limits

The table shows all three sets of 20 timed pairs at
[eb41762](https://github.com/Raynhardt-Van-Zyl/SPICECraft/commit/eb41762)
in a Linux x86-64 container on an Intel Xeon Platinum 8573C. The Rust
compiler was 1.100.1. Each invocation used `taskset -c 2` for the harness
and both release executables. Each pair alternates order after one warmup
per executable. Each cell gives median milliseconds and median absolute
deviation. Ratios divide scalar time by block time.

| Unknowns | Drive | Set | Scalar (ms) | Feature (ms) | Ratio |
| ---: | --- | ---: | ---: | ---: | ---: |
| 16 | Vdrive | 1 | 5.729 ± 1.405 | 6.386 ± 2.131 | 0.90× |
| 16 | Vdrive | 2 | 4.338 ± 0.582 | 4.095 ± 0.527 | 1.06× |
| 16 | Vdrive | 3 | 3.802 ± 0.572 | 4.434 ± 0.618 | 0.86× |
| 16 | Idrive | 1 | 4.560 ± 0.630 | 4.566 ± 0.535 | 1.00× |
| 16 | Idrive | 2 | 3.462 ± 0.283 | 4.239 ± 0.581 | 0.82× |
| 16 | Idrive | 3 | 3.829 ± 0.486 | 3.526 ± 0.379 | 1.09× |
| 256 | Vdrive | 1 | 22.150 ± 1.191 | 19.761 ± 0.829 | 1.12× |
| 256 | Vdrive | 2 | 21.203 ± 0.803 | 19.407 ± 0.549 | 1.09× |
| 256 | Vdrive | 3 | 21.136 ± 0.842 | 19.429 ± 0.634 | 1.09× |
| 256 | Idrive | 1 | 21.346 ± 0.883 | 20.028 ± 1.177 | 1.07× |
| 256 | Idrive | 2 | 21.475 ± 0.987 | 19.497 ± 0.961 | 1.10× |
| 256 | Idrive | 3 | 21.675 ± 1.360 | 19.861 ± 1.067 | 1.09× |

The 256-unknown sparse ladder was 1.07–1.12× faster in these runs. The
16-unknown dense control uses the scalar algorithm in both builds. Its
variation shows the noise floor for short CLI runs. These timings are
specific to this workload and include the cost of producing all the CSV.

The [solver tests](../spice-core/src/solver/mna/matrix/fixed_dc_tests.rs)
also exercise pivoting, failures and refinement. On a 160-node mesh with
high fill, faer 0.24 used different floating-point orders across columns.
The largest absolute difference observed was 6.94 × 10⁻¹⁷. The candidates
passed the equation checks. This experiment stays off by default because
the ladder timings alone cannot justify changing reproducibility on
other circuits.
