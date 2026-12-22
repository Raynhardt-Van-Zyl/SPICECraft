# Reverse diode breakdown in ngspice 44.2

The 10 V clamp from [#36](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/36)
settles at **5.140888698 V** with **4.859111302 mA** flowing from the
cathode to ground. These black-box measurements inform the diode model
in [#93](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/93).
They describe the reference simulator only.

## Reproduce

Use Python 3.10 or newer and an ngspice 44.2 executable. The
[script](diode_breakdown.py) uses the standard library and generates
the circuits itself. It accepts `--ngspice /path/to/ngspice` or `NGSPICE`.
From the repository root, run

```sh
python3 -B benchmarks/diode_breakdown.py
python3 -B benchmarks/diode_breakdown.py --deck clamp | ngspice -n -b
```

Each deck has a positive DC supply, a unit AC drive at 1 kHz and an
anode at ground. The first two cases add 1 kΩ between supply and
cathode. The clamp uses these circuit values.

```spice
* Reverse diode clamp
V1 src 0 DC 10 AC 1
R1 src out 1k
D1 0 out DZ
.model DZ D(IS=1e-14 BV=5.1 IBV=1m)
```

The CSV reports cathode voltage, signed junction voltage behind series
resistance, signed diode current, junction slope and supply admittance
`−I(V1)` in SI units. The last two columns give terminal current derivatives
for three direct drives. Each run checks current balance, both voltage
drops, the model below at the measured junction voltage, and real and
imaginary admittance. Relative tolerances are 1e−8 for these checks and
2e−6 for numerical derivatives, with a 1e−20 absolute floor. The script
prints only after all checks pass. The decks set `GMIN=1e-18` S to separate
leakage from the stabilizing conductance.

## Observations

At 27 °C, with `N=1` and the clamp model unless stated otherwise,
direct drive means the cathode is held at 5.1 V. The dialect case uses
`IS=1p BV=5 IBV=1m` from the [original dialect fixture](https://github.com/Raynhardt-Van-Zyl/SPICECraft/blob/0096eca963e1527900b3243bad6c6dde6ce8a82b/spice-core/tests/dialect/v1/breakdown.cir).

| Case | Cathode (V) | Junction (V) | Diode (mA) | Junction (mS) | Input (mS) |
|---|---:|---:|---:|---:|---:|
| Clamp | 5.140888698 | −5.140888698 | −4.859111302 | 187.864949 | 0.994705 |
| Dialect | 5.041412862 | −5.041412862 | −4.958587138 | 191.710924 | 0.994811 |
| Below BV | 5.05 | −5.05 | −0.144695976 | 5.594295 | 5.594295 |
| Direct | 5.1 | −5.1 | −0.999999998 | 38.662409 | 38.662409 |
| Above BV | 5.15 | −5.15 | −6.911042178 | 267.197539 | 267.197539 |
| RS = 10 Ω | 5.1 | −5.092513282 | −0.748671812 | 28.945456 | 22.447829 |
| RS = 100 Ω | 5.1 | −5.069384573 | −0.306154269 | 11.836662 | 5.420545 |
| N = 1.5 | 5.1 | −5.1 | −0.999999998 | 25.774939 | 25.774939 |
| N = 1.5, NBV = 2 | 5.1 | −5.1 | −0.999999999 | 19.331204 | 19.331204 |
| IS = 1 µA | 5.1 | −5.1 | −0.810519389 | 31.336632 | 31.336632 |

## Empirical equations

Write `v` for signed junction voltage, `T` and `T₀` for actual and nominal
Kelvin temperature, and `t` and `t₀` for their thermal voltages. The ratio
`|I|/g` in breakdown gives `t = 25.8649170072 mV` at 27 °C with `NBV=1`.
The inferred `t/T` is about 0.34 ppm below the engine's exact SI ratio.
For the default `EG=1.11` eV and `XTI=3`, the data fit

```text
s = AREA × IS × exp((3 ln(T/T₀) + 1.11 (1/t₀ − 1/t)) / N)
B = BV − TCV × (T − T₀)
b = NBV × t
```

`NBV` defaults to `N`, `TCV` to zero, and `IBV` to 1 mA. For
`IBV/s > B/t`, the observed knee magnitude `x` solves

```text
x = B − b ln(1 + IBV/s − x/t)
```

Use plain `t` in the `x/t` term even when `N` or `NBV` differs from one.
The script bisects between `B − b ln(1 + IBV/s)` and `B`. For the clamp
`x = 4.444882104 V`. At `IS=1u`, `x = 4.926765185 V`. Current at
`v = −BV` can therefore differ appreciably from `−IBV`.

The following branches reproduce the intrinsic measurements before
the parallel conductance `GMIN` and instance multiplier `M` are applied.

| Region in priority order | Current | Slope |
|---|---|---|
| `v ≥ −3Nt` | `s expm1(v/(Nt))` | `(I+s)/(Nt)` |
| No BV or `v ≥ −x` | `−s(1−p)`, `p=(3Nt/(−ev))³` with Euler's number `e` | `−3sp/v` |
| Breakdown | `−s exp((−v−x)/b)` | `−I/b` |

The cold and hot cases use `IS=1n TNOM=35` and direct drive. At −40 °C
the current is −1.000000 mA. At 100 °C it is −0.607437 mA. Recompute
the effective knee after scaling `IS` at each temperature. For
`IS=1u`, changing `AREA` from 1 to 2 gives −0.619114 mA. Changing
`M` from 1 to 2 instead gives −1.621039 mA. Area scales `s` while
`IBV` stays fixed. The effective series resistance is `r=RS/(AREA×M)`.

## Series resistance and derivatives

Let `g` be the junction slope after multiplying by `M`, neglecting
`GMIN`. In breakdown use `a=1/(1+rg)`. Implicit differentiation of
`Vd=v+rI` gives terminal derivatives `ga`, `−ga³/b` and
`ga⁴(3a−2)/b²`. The measurements below use a five-point stencil
on the real AC conductance at 0.2 mV spacing in signed terminal voltage.
The sign change in the third derivative matters for distortion.

| RS (Ω) | Second derivative (A/V²) | Third derivative (A/V³) |
|---:|---:|---:|
| 0 | −1.494781867 | 57.79186781 |
| 10 | −0.521976773 | 5.11097602 |
| 100 | −0.043950054 | −0.48724784 |

With `TT=1u` and zero depletion capacitance, direct drive gives
`Y = 0.03866240893 + j0.00024292308` S, consistent with
`Yj=g(1+jωTT)`. Include series resistance outside the junction
by using `Yin=Yj/(1+(r+Rload)Yj)`.

## Limits for an initial implementation

- Validate finite positive `BV`, `IBV` and `NBV`. An isolated `IBV` leaves
  ngspice in ordinary leakage. A diagnostic would make that omission clear.
- Below `IBV/s = B/t`, the probes fit `x=B`. For `IS=1u IBV=100u`,
  increasing cathode voltage from 5.10 to 5.11 V changes the slope from
  1.03e−13 S to 5.69e−5 S. Avoid differentiating across this boundary.
- A knee overlapping the `−3Nt` transition can be discontinuous. With
  `BV=0.5`, changing cathode voltage from 75 to 80 mV changes current
  magnitude from 9.45e−15 to 8.87e−11 A. Rejecting this regime would
  keep the initial scope explicit.
- For reverse bias, bracket the series junction between the terminal
  voltage and zero and limit Newton steps into the exponential region.
  A forward-only convexity argument does not cover this branch.
  These probes cover DC and small-signal AC. They do not validate
  transient charge history or establish avalanche noise behavior.
