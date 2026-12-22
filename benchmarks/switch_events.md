# Switching a capacitive load during a gate ramp

The gate of a voltage-controlled switch ramps from zero to 1 V in 200 ns.
It crosses 0.525 V at 105 ns. A step from 104 to 105.01 ns sees the new
conductance at its endpoint even though the switch has been closed for
only 10 ps. Using that conductance over the preceding interval overcharges
the capacitor. The original 2 ns run reported **3.35547 V** at 105.01 ns.
The [piecewise RC calculation](switch_events.py) gives **0.099503 V**.

## Reproduce

```spice
* Charging a 1 nF capacitor from 10 V
Vs vdd 0 10
Vg g 0 PWL(0 0 200n 1)
S1 vdd out g 0 SW1
.model SW1 SW(RON=1 ROFF=1e12 VT=.525)
R1 out 0 100k
C1 out 0 1n
.tran 2n 105.01n
.end
```

Use the script from this checkout with Python 3.10 or later. The two
paths below isolate the effect of locating a switch transition. Omit
`--ngspice` for the closed-form comparison alone. Omit `--baseline` to
exercise a single build.

```sh
git worktree add --detach ../switch-before a1d456192054430e10cc6641b3686c97debc8906
git worktree add --detach ../switch-after 68839460781df974b4b6e783c1b520a752550ccf
(cd ../switch-before && cargo build --release --locked --bin spicecraft --target-dir target)
(cd ../switch-after && cargo build --release --locked --bin spicecraft --target-dir target)
python3 -B benchmarks/switch_events.py \
  --baseline ../switch-before/target/release/spicecraft \
  --binary ../switch-after/target/release/spicecraft --ngspice "$(command -v ngspice)"
```

## Reference and error limits

For turn-off, reverse the gate pins, set the threshold to −0.525 V and
use a 1 Ω load. Both circuits have an approximately 1 ns time constant
after switching. For a switch conductance G and load resistance R use

```text
Y = G + 1/R + 1e−12
Veq = 10 G / Y
V(t) = Veq + (Vinitial − Veq) exp(−Y Δt / C)
```

The initial voltage is the equilibrium for the old conductance. Δt is
zero before the crossing and the time since crossing afterwards. Check
the error at every saved time, including the initial voltage, the last
sample and both sides of the edge. The candidate must stay within 0.6 mV,
each reference point within 1.1 mV. The external run uses ngspice 44.2
with two maximum step sizes. Its samples approach the exact solution as
the interval gets smaller.

The CLI also checks time order, the two source voltages, the endpoint,
and the accepted and rejected counts. The [Rust tests](../spice-core/tests/switch_events.rs)
include signed current controls, a gate driven by another capacitor, and
a triangular drive with three integration methods.

## Measured results

The initial step varies while the physical threshold time stays fixed.
The peak column covers the full saved trace. Rejections include the
intervals subdivided to locate the edge. A rejected solution must never
advance an inductor current, a capacitor voltage or the switch state.

| Edge | Build | Step | Stop | Exact V | Final V | Peak error (mV) | Accepted | Rejected |
| --- | --- | --- | --- | ---: | ---: | ---: | ---: | ---: |
| on | baseline | 2n | 105.01n | 0.09950265 | 3.35547113 | 3255.96849 | 53 | 0 |
| on | candidate | 2n | 105.01n | 0.09950265 | 0.09949848 | 0.00424 | 73 | 20 |
| on | baseline | 1.7n | 105.01n | 0.09950265 | 3.95768887 | 3858.18622 | 62 | 0 |
| on | candidate | 1.7n | 105.01n | 0.09950265 | 0.09950395 | 0.00130 | 82 | 20 |
| on | baseline | 0.5n | 105.01n | 0.09950265 | 0.04975224 | 49.75041 | 211 | 0 |
| on | candidate | 0.5n | 105.01n | 0.09950265 | 0.09950261 | 0.00005 | 222 | 20 |
| on | baseline | 2n | 105.1n | 0.95162626 | 3.54837515 | 2596.74889 | 53 | 0 |
| on | candidate | 2n | 105.1n | 0.95162626 | 0.95163044 | 0.00429 | 114 | 20 |
| on | baseline | 1.7n | 105.1n | 0.95162626 | 4.11763069 | 3166.00444 | 62 | 0 |
| on | candidate | 1.7n | 105.1n | 0.95162626 | 0.95162906 | 0.00286 | 136 | 20 |
| on | baseline | 0.5n | 105.1n | 0.95162626 | 0.47619120 | 475.43505 | 211 | 0 |
| on | candidate | 0.5n | 105.1n | 0.95162626 | 0.95162590 | 0.00048 | 312 | 20 |
| off | baseline | 2n | 105.01n | 4.95024917 | 3.32225914 | 1627.99003 | 53 | 0 |
| off | candidate | 2n | 105.01n | 4.95024917 | 4.95025125 | 0.00212 | 73 | 20 |
| off | baseline | 1.7n | 105.01n | 4.95024917 | 3.02114804 | 1929.10113 | 62 | 0 |
| off | candidate | 1.7n | 105.01n | 4.95024917 | 4.95024852 | 0.00065 | 82 | 20 |
| off | baseline | 0.5n | 105.01n | 4.95024917 | 3.96019900 | 1000.00000 | 211 | 0 |
| off | candidate | 0.5n | 105.01n | 4.95024917 | 4.95024798 | 0.00119 | 241 | 20 |
| off | baseline | 2n | 105.1n | 4.52418709 | 3.22580645 | 1298.38064 | 53 | 0 |
| off | candidate | 2n | 105.1n | 4.52418709 | 4.52418500 | 0.00215 | 114 | 20 |
| off | baseline | 1.7n | 105.1n | 4.52418709 | 2.94117647 | 1583.01062 | 62 | 0 |
| off | candidate | 1.7n | 105.1n | 4.52418709 | 4.52418569 | 0.00143 | 136 | 20 |
| off | baseline | 0.5n | 105.1n | 4.52418709 | 3.61904762 | 1000.00000 | 211 | 0 |
| off | candidate | 0.5n | 105.1n | 4.52418709 | 4.52418597 | 0.00119 | 331 | 20 |

| Edge | ngspice maximum step | 105.01 ns (V) | 105.1 ns (V) |
| --- | --- | ---: | ---: |
| on | 1p | 0.09851013 | 0.95071920 |
| on | 0.25p | 0.09925499 | 0.95139990 |
| off | 1p | 4.95074500 | 4.52464100 |
| off | 0.25p | 4.95037300 | 4.52430000 |

## Limits

An endpoint comparison can miss a brief excursion that returns to the
same state between samples. Bound the maximum step to resolve the drive.
After a threshold crossing the circuit itself can have much faster poles.
The original event bracket alone does not control this later error.
The [subsequent adaptive restart](switch_poles.md) addresses fast settling
and measures the cost of the extra steps.

For example, change the supply above to 1 V and the capacitor to 100 fF.
The new time constant is about 100 fs. In the measured candidate the
default 2 ps controller minimum allowed a peak of 1.818 V. With
`--tran-min-step 1e-15` the same simulation peaked at 0.99999003 V
and ended at 0.99999000 V. Check peak as well as final error when
refining the minimum.
