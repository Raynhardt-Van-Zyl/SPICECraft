# Diagnose timestep error in coupled windings

How small should the first step be to resolve the leakage mode of a tightly
coupled pair? In [windings.cir](windings.cir), the first 20 ps interval
misses the secondary voltage by **7.301 mV**. The [study](winding_study.py)
finds two finer settings that meet a 4 µV and 4 nA target, even with the
minimum-step warning still active.

Use Python 3.8 or later and the SPICECraft CLI with `--tran-stats`. From
the repository root, run

```sh
cargo build --locked --release --bin spicecraft
python3 workflows/winding_study/winding_study.py
python3 workflows/winding_study/winding_study.py --reverse
python3 workflows/winding_study/winding_study.py --csv > winding-summary.csv
```

Use `--binary PATH` for an existing executable. The default study runs
ten simulations. `--reverse` negates the coupling coefficient. The CSV
includes all [step counters](../../ANALYSES.md#transient-step-statistics).
Warnings go to standard error.

## Read the results

`TSTEP` is the request in the deck. `first` is the time of the first
accepted sample after zero. `min` reports `startup_at_minimum`. A **yes**
means the solver reached its minimum and accepted that interval without a
half-step check. Compare the measured errors before trusting the result.

Selected runs on SPICECraft `85df3e4` gave these values.

| k | TSTEP (ps) | First (ps) | Accepted | Min | First I2 (µA) | Peak Vs error (µV) | Peak I2 error (nA) |
|---:|---:|---:|---:|:---:|---:|---:|---:|
| 0.9999 | 20000 | 20 | 59 | yes | −83.328 | 7301.290 | 7301.290 |
| 0.9999 | 1000 | 1 | 611 | yes | −4.950 | 24.588 | 24.588 |
| 0.9999 | 100 | 1 | 611 | yes | −4.950 | 24.588 | 24.588 |
| 0.9999 | 0.25 | 0.25 | 2584 | yes | −1.247 | 1.556 | 1.556 |
| 0.9999 | 0.125 | 0.125 | 3471 | yes | −0.624 | 0.390 | 0.390 |
| 0.999 | 1000 | 1.953 | 1944 | no | −0.974 | 0.951 | 0.951 |

For this adaptive startup the minimum is `min(TSTEP, max(1 ps, TSTEP/1000))`.
At 0.9999 coupling, both 1 ns and 100 ps requests hit the same 1 ps
minimum. To get through the plateau, reduce `TSTEP` below 1 ps. The minimum
then follows the request, so the flag stays on. Halving 0.25 ps reduced
the error almost fourfold and cost 887 additional accepted intervals.
At 0.999 coupling the fast mode is ten times slower and a checked first
interval already meets the target with a 1 ns request.

## Keep the original step and extend the run

Use the CLI's `--tran-min-step` option to lower the adaptive minimum without
also lowering the growth ceiling. The following study keeps `TSTEP = 20 ns`
and extends the stop time to **2 µs**. It runs six minima at `k = 0.9999`.
It accepts the same `--reverse`, `--binary` and `--csv` options. CSV adds
a `minimum_ps` column. The CLI itself takes the minimum in seconds.

```sh
python3 workflows/winding_study/winding_study.py --sweep-minimum
python3 workflows/winding_study/winding_study.py --sweep-minimum --reverse --csv
```

| Minimum (ps) | First (ps) | Accepted | At minimum | Peak Vs error (µV) |
| ---: | ---: | ---: | :---: | ---: |
| 20 | 20 | 231 | yes | 7301.290 |
| 5 | 5 | 339 | yes | 575.764 |
| 1 | 1 | 783 | yes | 24.588 |
| 0.25 | 0.25 | 2005 | yes | 1.556 |
| 0.1 | 0.1526 | 2123 | no | 0.868 |
| 0.05 | 0.1526 | 2123 | no | 0.868 |

At 0.1 ps the controller accepts a step above the minimum after 17
rejections and 36 half-step solves. Halving the minimum again leaves the
trajectory unchanged. In contrast, reducing `TSTEP` itself to 0.125 ps
limits growth to 12.5 ps and exhausts the 100,000-step budget before
2 µs. See the [solver limits](../../ANALYSES.md#transient-step-statistics).
The results here apply to the specified circuit and saved samples only.

## Inspect the coarse run

```sh
target/release/spicecraft --strict --tran-stats \
  --tran-probe 'V(p)' --tran-probe 'V(s)' \
  --tran-probe 'I(L1)' --tran-probe 'I(L2)' \
  workflows/winding_study/windings.cir > windings.csv
```

The solver rejected ten startup trials and performed twenty private half
steps. The CSV contains time zero and 59 accepted intervals. At 20 ps,
`V(s)` is 83.328 mV and `I(L2)` is −83.328 µA. The exact values are
90.630 mV and −90.630 µA. Both currents are positive into the first named
terminal. Reversing coupling flips both secondary signs. The 1 kΩ load
maps each microvolt of error to approximately one nanoampere.

## How the check works

The 1 V drive starts with zero winding currents under `UIC`. Both windings
have `L = 1 mH`, `R = 1 kΩ` and `Y = 1/R + 1 pS` including the node shunt.
The sum and difference of their voltages decay independently. At each
returned time `t` the client evaluates

```text
E± = exp(−t / (L (1 ± k) Y))
Vp = (E+ + E−) / (2 R Y)
Vs = (E+ − E−) / (2 R Y)
I1 = 1/R − Y Vp
I2 = −Y Vs
```

The fast time constant is about 100 ps at `k = 0.9999`. Peak error means
the largest absolute difference for each probe at its own run's sample
times. The default 20 ns window covers startup and misses long-term settling.
Peaks between samples can go undetected. Explicit `TMAX` changes startup
behavior. Keep it omitted to reproduce the study. See the
[longer winding benchmark](../../benchmarks/passive_mutual.md) for limits.

The client checks simulator exit status, counters, complete traces and
current balance within 10 pA. It rejects errors above 1% of the 1 V or
1 mA drive scale on any run. Both finest runs at each coupling must meet
the 4 µV and 4 nA targets on all four probes. Failure exits nonzero and
suppresses the summary. Run the client tests without a simulator using
`python3 -B -m unittest discover -s workflows/winding_study`.
