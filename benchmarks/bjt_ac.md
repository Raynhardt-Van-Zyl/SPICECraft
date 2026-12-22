# Compiled common-emitter AC sweeps

The [benchmark](bjt_ac.py) alternates 1 kΩ and 2 kΩ collector loads on
a 3 V supply. Each grounded-emitter NPN uses the same 0.57 V bias and
1 mV phasor at 23°. Two voltage sources add four unknowns beyond the
collector nodes. The dense control has 20 unknowns. The sparse examples
have 132 and 260.

## Reproduce

Use Python 3.10 or newer. The baseline includes compiled FET and linear
controlled-source stamps. The candidate includes bipolar charge updates.
Both builds use the default numerical LU.

```sh
git worktree add --detach ../bjt-before 84e50f65ad902c82e2ef3994cee0e793c5f80ca0
git worktree add --detach ../bjt-after 500ddc4d01c3b7e66c0123dececfdf8bc98db8e3
(cd ../bjt-before && cargo build --release --locked --bin spicecraft --target-dir target)
(cd ../bjt-after && cargo build --release --locked --bin spicecraft --target-dir target)
python3 -B benchmarks/bjt_ac.py --pairs 10 \
  --baseline ../bjt-before/target/release/spicecraft \
  --candidate ../bjt-after/target/release/spicecraft
```

## Independent calculation

The script bisects the DC load line in collector voltage for each resistor.
It includes the 1 pS node shunt and checks that each solution is in forward
active operation. For junction currents IF and IR, the collector current
is `(IF − IR) D − IR/BR`, where `D = 1 − Vbc/VAF − Vbe/VAR`.

Differentiate this current in Vbe and Vbc to obtain the low-frequency
gain terms. The base-emitter charge includes `TF × IF × D`. Its derivative
in Vbc is `−TF × IF / VAF`, so changes in collector voltage affect base
current even at a fixed base voltage. Include both depletion capacitances,
the reverse transit term and the base shunt. Collector resistor currents
give the signed supply current.

The runner checks all node magnitudes and phases, then the real and
imaginary current into each source separately, at 65 frequencies from
DC to 64 MHz. Tolerances are 1e−8 relative or 2e−10 absolute in volts,
amperes and radians. It also requires byte-identical CSV across builds,
worker counts and repetitions. The [public tests](../spice-core/tests/compiled_bjt_ac.rs)
exercise both polarities and saturation. The [matrix tests](../spice-core/src/solver/mna/ac_plan/bjts.rs)
cover tied terminals, cancellation and contributions from other devices.

## Measurements

Linux x86-64, Xeon Platinum 8573C with five CPUs available and a four-core
quota, rustc 1.100.1. Each row measures one warmup pair followed by ten
alternating timed pairs of fresh processes. Elapsed time includes parsing,
bias, worker startup, AC and node CSV. Medians and median absolute deviations
are in milliseconds. Each speedup compares builds at the same worker count.

### Run 1

| BJTs | AC unknowns | Workers | Baseline | MAD | Candidate | MAD | Speedup |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 16 | 20 | 1 | 4.394 | 0.088 | 4.287 | 0.134 | 1.03× |
| 16 | 20 | 4 | 6.434 | 0.225 | 6.488 | 0.199 | 0.99× |
| 128 | 132 | 1 | 20.009 | 1.879 | 10.532 | 0.401 | 1.90× |
| 128 | 132 | 4 | 19.568 | 1.410 | 11.014 | 1.093 | 1.78× |
| 256 | 260 | 1 | 47.899 | 11.635 | 28.385 | 5.563 | 1.69× |
| 256 | 260 | 4 | 32.925 | 1.309 | 16.407 | 0.640 | 2.01× |

### Run 2

| BJTs | AC unknowns | Workers | Baseline | MAD | Candidate | MAD | Speedup |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 16 | 20 | 1 | 4.437 | 0.165 | 4.417 | 0.225 | 1.00× |
| 16 | 20 | 4 | 6.012 | 0.207 | 6.099 | 0.231 | 0.99× |
| 128 | 132 | 1 | 21.888 | 3.442 | 12.375 | 1.751 | 1.77× |
| 128 | 132 | 4 | 20.952 | 2.640 | 11.300 | 0.979 | 1.85× |
| 256 | 260 | 1 | 38.180 | 3.676 | 17.857 | 1.342 | 2.14× |
| 256 | 260 | 4 | 32.791 | 1.834 | 15.335 | 0.521 | 2.14× |

The sparse cases improved by 1.69–2.14×. The dense control stayed near
parity. In the first run the larger serial case showed substantial
dispersion. Four workers helped the larger bank but did not reliably
reduce the elapsed time at 128 transistors.
