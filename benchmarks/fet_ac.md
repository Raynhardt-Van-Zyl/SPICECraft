# Mixed common-source AC sweeps

> **Measured before the worker change.** These builds do not contain `42e1858`,
> which keeps sparse LU on the [calling thread](sparse_workers.md). The times with
> one worker are therefore too high for `main`.

The [benchmark](fet_ac.py) compares ordinary per-frequency JFET and MOS1
stamps with a compiled fixed-bias sweep. It runs two amplifier families on
the same 10 V rail. Three voltage sources add six unknowns beyond the
individual drains. The 16-stage control stays below the sparse threshold.

## Reproduce

Use Python 3.10 or newer. From the checkout containing the benchmark, build
the baseline and first runtime change with identical settings.

```sh
git worktree add --detach ../fet-before 5fcb721ef7b1d6afc456d6c8504e9fa918897a99
git worktree add --detach ../fet-after b7510ddffd7b7c9f017f5c64db6d66f69a9728c5
(cd ../fet-before && cargo build --release --locked --bin spicecraft --target-dir target)
(cd ../fet-after && cargo build --release --locked --bin spicecraft --target-dir target)
python3 -B benchmarks/fet_ac.py --baseline ../fet-before/target/release/spicecraft \
  --candidate ../fet-after/target/release/spicecraft --pairs 10
```

Both builds include the diode AC layout. The only intervening engine
change is the JFET and MOS1 plan. The [shared runner](ac_compare.py) first
requires identical CSV bytes for both builds with one and four workers,
for all nodes and a separate probe run. A warmup pair precedes ten timed
pairs alternating execution order. The full node run measures startup,
parsing, bias, AC, thread scheduling and output. Every timed run also
checks the saved bytes outside the clock interval.

## Independent checks

- An NJF with 1 kΩ drain resistance and −0.5 V gate bias sees 1 V AC at
  30°. Its 12 pF and 5 pF junctions operate in reverse bias.
- An NMOS with 2 kΩ drain resistance and 2 V gate bias sees 0.5 V AC at
  −45°. Its source and body share ground. Overlaps depend on the 12 µm
  width and 3 µm length. The 17 pF drain junction depends on drain bias.
- For each family the script solves the saturated DC load line including
  the 1 pS shunt, then checks saturation. With small-signal slopes `gm`
  and `gds` the drain gain is
  `(s Cgd − gm) / (1/R + gds + 1 pS + s (Cgd + Cbd))`, with `s = jω`.
  Summing resistor and gate currents gives the signed current into the
  positive terminal of each source.
- Each of 65 frequencies from DC through 640 MHz must match the calculated
  magnitudes, phases, real and imaginary source currents. The comparison
  allows 1e−8 relative or 2e−10 absolute in volts, radians and amperes.

## Measurements

Linux x86-64, Xeon Platinum 8573C with five CPUs available and a four-core
quota, rustc 1.100.1. Times and median absolute deviations (MAD) are in
milliseconds. Each ratio compares builds at the same worker count.

### Run 1

| Stages | AC unknowns | Workers | Baseline | MAD | Candidate | MAD | Speedup |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 16 | 22 | 1 | 5.525 | 1.150 | 5.856 | 0.979 | 0.94× |
| 16 | 22 | 4 | 8.986 | 1.743 | 8.037 | 1.956 | 1.12× |
| 128 | 134 | 1 | 23.516 | 3.206 | 10.499 | 0.949 | 2.24× |
| 128 | 134 | 4 | 19.871 | 0.905 | 11.029 | 1.513 | 1.80× |
| 256 | 262 | 1 | 135.376 | 2.269 | 108.728 | 6.588 | 1.25× |
| 256 | 262 | 4 | 65.373 | 3.730 | 43.769 | 5.596 | 1.49× |

### Run 2

| Stages | AC unknowns | Workers | Baseline | MAD | Candidate | MAD | Speedup |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 16 | 22 | 1 | 4.773 | 0.279 | 4.599 | 0.152 | 1.04× |
| 16 | 22 | 4 | 7.836 | 1.148 | 7.164 | 0.922 | 1.09× |
| 128 | 134 | 1 | 22.188 | 2.800 | 11.129 | 1.424 | 1.99× |
| 128 | 134 | 4 | 23.939 | 2.927 | 11.066 | 0.669 | 2.16× |
| 256 | 262 | 1 | 136.929 | 10.076 | 112.815 | 8.788 | 1.21× |
| 256 | 262 | 4 | 77.282 | 4.312 | 41.929 | 3.763 | 1.84× |

Sparse sweeps improved by 1.21–2.24× across the two runs. The dense control
showed no consistent gain at one worker. Four workers helped the larger
case but barely changed the elapsed time at 128 stages on the compiled
path. Doubling the stage count still increased serial latency roughly
tenfold. Part of this came from threads that the sparse library started by
itself. A [later change](sparse_workers.md) removed them and cut the 256-stage
time with one worker from 105 to 49 ms. The [partition experiment](ac_partitions.md)
tested a split of circuits with shared rails. It stays in the tests.
