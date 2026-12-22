# Sparse worker budgets

A host application may want to set up its own Rayon pool after running a
simulation. With faer's Rayon support, requesting the library's default
parallelism can start the global registry, even when the sparse kernel
finishes on the calling thread. This matters for a serial solve and for
the DC bias on the caller before a parallel sweep. Once inside a private
sweep worker, Rayon already sees that worker's pool.

SPICECraft now runs sparse LU on the calling thread by default. Independent
sweep jobs still use the private worker pool. The optional `parallel-faer`
Cargo feature restores the previous behavior. A host can also enable
`faer/rayon` through feature unification. Recheck numerical agreement when
changing builds since high-fill factors can take different arithmetic paths.

## Reproduce

Use a Linux host with Python 3.10 or newer. The thread study also needs
strace with delay injection support (tested on 6.13) and permission to
trace a child process. Run from the checkout
containing the scripts.

```sh
git worktree add --detach ../scope-before 94fcb8a2ee4112726016c6ce0b2c102b314d26ba
git worktree add --detach ../scope-after 42e18586936d3e2f72570b23f468feea48857289
(cd ../scope-before && cargo build --release --locked --bin spicecraft --target-dir target)
(cd ../scope-after && cargo build --release --locked --bin spicecraft --target-dir target)
old=../scope-before/target/release/spicecraft
new=../scope-after/target/release/spicecraft
python3 -B benchmarks/sparse_workers.py --baseline "$old" --candidate "$new"
for case in fet diode mesh; do
  python3 -B "benchmarks/${case}_ac.py" --baseline "$old" --candidate "$new" --pairs 8
done
cargo test --locked -p spice-core --test sparse_worker_scope
```

## Thread starts

The [trace runner](sparse_workers.py) counts successful thread starts
per process, excluding the main thread. It verifies private thread names
and byte-identical CSV for each circuit. A short job can exit while a
worker is still starting. The tracer holds the final `exit_group` call
for 50 ms to let that worker register its name. It still checks every
successful thread start and requires the exact private worker indices.
Thread counts do not imply simultaneous CPU use. The [subprocess tests](../spice-core/tests/sparse_worker_scope.rs)
independently check that the host can initialize Rayon after a sparse
operating point, an AC sweep or a biased parallel AC sweep.

| Circuit | RAYON_NUM_THREADS | Workers | Baseline starts | Candidate starts |
| --- | ---: | ---: | ---: | ---: |
| RC 99 | 2 | 1 | 0 | 0 |
| RC 99 | 2 | 4 | 4 | 4 |
| RC 99 | 4 | 1 | 0 | 0 |
| RC 99 | 4 | 4 | 4 | 4 |
| RC 100 | 2 | 1 | 2 | 0 |
| RC 100 | 2 | 4 | 4 | 4 |
| RC 100 | 4 | 1 | 4 | 0 |
| RC 100 | 4 | 4 | 4 | 4 |
| FET 262 | 2 | 1 | 2 | 0 |
| FET 262 | 2 | 4 | 6 | 4 |
| FET 262 | 4 | 1 | 4 | 0 |
| FET 262 | 4 | 4 | 8 | 4 |

## Elapsed time

Linux x86-64, Xeon Platinum 8573C, five logical CPUs available with a
four-core quota, rustc 1.100.1. Each case uses one warmup and eight
alternating pairs of fresh processes without tracing. Times include
parsing, bias where applicable, worker startup, solving and node CSV.
Columns show medians and median absolute deviations in milliseconds.
Each speedup compares builds with the same number of workers.

All checks required identical CSV across workers and builds, plus
independent phasor checks at every frequency within 1e−8 relative or
2e−10 absolute in volts, amperes and radians.

### Mixed JFET and MOS1 stages

The [amplifier calculation](fet_ac.md) checks the signed currents of
three shared voltage sources in addition to the node gains at 65 points.

| Stages | AC unknowns | Workers | Baseline | MAD | Candidate | MAD | Speedup |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 16 | 22 | 1 | 4.795 | 0.272 | 4.605 | 0.257 | 1.04× |
| 16 | 22 | 4 | 8.641 | 1.413 | 8.168 | 0.685 | 1.06× |
| 128 | 134 | 1 | 11.710 | 2.224 | 9.701 | 0.424 | 1.21× |
| 128 | 134 | 4 | 10.455 | 0.989 | 10.210 | 0.528 | 1.02× |
| 256 | 262 | 1 | 105.430 | 5.116 | 49.175 | 3.115 | 2.14× |
| 256 | 262 | 4 | 37.968 | 3.729 | 35.020 | 1.408 | 1.08× |

### Biased diode loads

The [junction calculation](diode_ac.md) checks 65 points including the
signed supply current.

| Diodes | AC unknowns | Workers | Baseline | MAD | Candidate | MAD | Speedup |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 16 | 34 | 1 | 5.749 | 0.164 | 5.903 | 0.355 | 0.97× |
| 16 | 34 | 4 | 6.700 | 0.186 | 6.334 | 0.361 | 1.06× |
| 128 | 258 | 1 | 11.504 | 0.466 | 10.600 | 0.358 | 1.09× |
| 128 | 258 | 4 | 11.410 | 0.596 | 10.386 | 0.369 | 1.10× |
| 256 | 514 | 1 | 23.433 | 3.369 | 22.686 | 3.913 | 1.03× |
| 256 | 514 | 4 | 28.414 | 4.004 | 22.746 | 1.585 | 1.25× |

### Fully connected network

The [mesh generator](mesh_ac.py) joins all pairs with 50 kΩ and connects
1 kΩ and 1 nF in parallel from each node to ground. Alternating ±1 mA
drives sum to zero, so the node voltages sum to zero. With N nodes this
gives `Vi = Ii / (1/1000 + 1e−12 + N/50000 + jω × 1e−9)`. Check every
node and separate real and imaginary probes at 17 points from DC to 4 MHz.

| Nodes | AC unknowns | Workers | Baseline | MAD | Candidate | MAD | Speedup |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 64 | 64 | 1 | 20.682 | 0.532 | 20.038 | 0.295 | 1.03× |
| 64 | 64 | 4 | 18.063 | 0.702 | 19.309 | 1.741 | 0.94× |
| 128 | 128 | 1 | 51.261 | 1.864 | 44.930 | 6.126 | 1.14× |
| 128 | 128 | 4 | 37.538 | 2.837 | 35.641 | 3.379 | 1.05× |
| 256 | 256 | 1 | 200.638 | 7.765 | 167.296 | 3.540 | 1.20× |
| 256 | 256 | 4 | 154.653 | 20.505 | 138.638 | 6.504 | 1.12× |

The strongest improvement here came from running the 256-stage transistor
case with one worker. The 256-node mesh also improved at both worker
counts. Smaller controls varied, including a slowdown at 64 nodes with
four workers. Large coupled factors can still benefit from internal
parallelism on other hardware. Use the optional build to measure that
tradeoff on the target workload.
