# Multicore sweep baseline

> **Historical result.** This page measures `3c9adf0`, an early version with
> sweep workers. Later changes reuse the sparse layout and symbolic analysis
> across frequencies, so the `ac-ladder` rows do not describe `main`. See
> [AC layout](ac_layout.md) for the current AC path. Run
> `python3 benchmarks/sweeps.py` before you choose a worker count.

Measured on a shared Linux host with a four-CPU quota at
[3c9adf0](https://github.com/Raynhardt-Van-Zyl/SPICECraft/commit/3c9adf0f3204915f83efec77cef973fa7f73889d).
Use the [benchmark commands and deck definitions](README.md) to repeat the
experiment. These measurements compare one, two and four workers in the
same release build. They establish an initial baseline on this host.
They do not predict relative performance against other simulators.

## Results

- The 2,049-point nonlinear parameter sweep fell from 364 ms to 131 ms
  with four workers. Each trial has its own circuit, bias and output row.
- The 1,025-point AC ladder fell from 225 ms to 162 ms. At
  this commit the caller stamped every matrix and the workers solved them.
  Bias, device calls and CSV output were serial.
- Starting four workers for a nine-point filter cost more than it saved.
  One worker remains the default.

All CSV results were checked against the serial run. Timings include
process startup and export. The observed variation warrants measuring on
dedicated hardware before choosing any automatic threshold.

| Case | Nodes | Points | Expected solver | Workers | Median ms | MAD ms | Speedup |
|---|---:|---:|---|---:|---:|---:|---:|
| ac-small | 2 | 9 | nalgebra dense | 1 | 1.137 | 0.112 | 1.000x |
| ac-small | 2 | 9 | nalgebra dense | 2 | 1.566 | 0.108 | 0.726x |
| ac-small | 2 | 9 | nalgebra dense | 4 | 1.879 | 0.214 | 0.605x |
| ac-ladder | 129 | 1025 | faer sparse | 1 | 225.430 | 18.753 | 1.000x |
| ac-ladder | 129 | 1025 | faer sparse | 2 | 196.906 | 9.014 | 1.145x |
| ac-ladder | 129 | 1025 | faer sparse | 4 | 161.859 | 3.343 | 1.393x |
| param-diodes | 17 | 2049 | nalgebra dense | 1 | 363.930 | 12.622 | 1.000x |
| param-diodes | 17 | 2049 | nalgebra dense | 2 | 216.324 | 13.227 | 1.682x |
| param-diodes | 17 | 2049 | nalgebra dense | 4 | 130.774 | 8.281 | 2.783x |

## Environment

```text
OS: Linux 6.18.64 x86_64
CPU: AMD EPYC 9V74 80-Core Processor, logical CPUs: 5, affinity: 5, cpu.max: 400000 100000
Python: 3.12.14, local compiler: rustc 1.100.1 (20ddd0171 2026-11-25)
Binary SHA-256: ad8cb25737d8eb4dfb53c86bd5d68a8196bea15c25567aba70695ff2455ac8b6
One warmup and six timed runs per worker count. All CSV parity checks passed.
```

An earlier run of the same scheduling algorithm measured 3.30× for the
four-worker diode sweep and 1.37× for the ladder. The table above uses the
repeat run with the binary identity check enabled. For future comparisons,
keep both spread and absolute time next to each speedup.
