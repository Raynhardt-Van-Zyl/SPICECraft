# Comparing SPICECraft with ngspice

If a deck gives another result in ngspice, look at the [known differences](#known-differences).

The 151 [reference tests](spice-core/tests/ngspice_reference.rs) compare 3,440 scalar
values from SPICECraft's Rust API with results from a separate ngspice process.
They are ignored by default. Put ngspice on `PATH` or set `NGSPICE` to the full
path of a trusted executable. From the repository root, run

```sh
cargo test --locked -p spice-core --test ngspice_reference -- --ignored --nocapture --test-threads=1
```

GitHub Actions is switched off for this repository, so these tests run only when
you start them. The [workflow file](.github/workflows/ngspice.yml) records how to
get the same simulator: a Debian amd64 package for ngspice 44.2+ds-1 and its
SHA-256 digest.

To check the counts above as well, run the comparison through the check script.
It fails on another ngspice version, a missing comparison or an outdated count.
Update the totals and the tolerance table when you add a reference.

```sh
scripts/check.sh --reference
```

The script then runs [`deck_check.py`](scripts/deck_check.py). It compares the measurements in
the [user decks](scripts/decks) with ngspice, each within the limit in its deck. It also
compares the bias and the small signals of 300 random circuits with a fixed seed. A circuit
with feedback can have several biases. If the two programs find different ones, ngspice must
keep the bias of SPICECraft when it starts there. The script also confirms the references of
the [transient decks](#transient-decks-with-their-own-references).

The reference tests send fixed decks on standard input with `ngspice -n -b` and read named
scalars in the C locale. They use no intermediate files or network services.
The reference run used ngspice 44.2 on Linux. Other versions may differ in their
control commands or output conventions.

| Circuit and measurement | Allowed difference |
|---|---|
| Mixed-case divider terminal names, input and output voltage | 1 nV absolute |
| 9 V divider operating point, transfer gain and port resistances | 1e−8 relative |
| `.TF I(Vsense)`, gain and both port resistances on 12 linear circuits and one biased diode | 1e−8 relative on linear circuits and 10 ppm on the diode |
| Loaded and unpowered divider `.SENS V(out)` | 1e−8 relative on bias and source sensitivities, 2 ppm on resistor sensitivities |
| Loaded diode `.SENS V(out)` against centered ngspice DC sweeps | 2 µV absolute on bias and 5 ppm relative on sensitivities |
| Loaded ladder `.SENS V(a,b)` and `.SENS I(Vsense)`, 90 bias and sensitivity comparisons | 2 ppm relative |
| Diode voltage and branch current sensitivity against centered ngspice DC sweeps | 10 ppm relative on bias and sensitivities |
| 0 to 1 V source sweep with 0.3 V steps | Larger of 1 pV and 1e−8 relative |
| Divider `.DC R1` sweeps in both directions | Exact resistance grid and 1e−8 relative on voltage |
| Divider with resistor temperature coefficients, 21 operating points and 24 nested sweep points | Exact inner grids and 1e−8 relative on voltage |
| Divider sensitivities to nominal resistance at −40 and 85 °C | 1e−8 relative on voltage and both absolute and normalized sensitivities |
| Temperature-dependent RC filter at −40 and 85 °C | 1e−8 relative per complex transfer component and 1 ppm on input and output noise |
| Diode `.DC TEMP` sweeps in both directions | Exact temperature grid and 2 µV absolute on voltage and changes from the first sample |
| `.STEP TEMP LIST 85 -40 20 85` with a diode and a temperature-dependent feed resistor | 0.5 µV on diode drop and 0.5 nA on sense current |
| Nested `.DC` divider sweep, 12 resistance and voltage pairs | Exact grids and 1e−8 relative on output voltage |
| Nested `.DC` NPN collector curves, 12 voltage and current pairs | Exact collector voltage grid, 1e−18 A on base drive, 2 µV on base voltage, larger of 10 pA and 2 ppm on collector current |
| `.STEP PARAM` with derived parameters, 34 node voltages at nine operating points | 20 nV absolute |
| `.STEP PARAM` with diode, NPN and resistor model expressions, ten node voltages per circuit | 1 µV for the diode and NPN, 20 nV for the resistor dividers |
| Signed divider sweeps and RC frequency response, 28 DC and 25 AC `.MEAS` results | 2 ppm relative |
| `MAX_AT` and `MIN_AT`, 12 DC coordinates, 6 AC frequencies and 4 transient times | 2 ppm relative |
| First AC crossing frequency and phase from raw ngspice samples | 1e−7 relative |
| AC branch currents, 18 projections and 14 measurements including voltage crossings | 1e−7 relative for projections and 2 ppm for `meas` results |
| Signed branch currents, 20 DC and 10 transient measurements including mixed current and voltage events | 2 ppm relative |
| DC gain, AC bandwidth and transient delay reports, 7 measurements and 10 derived `.MEAS PARAM` results | 5 ppm relative |
| Current-controlled switch and F source sensing either direction, output and mirrored voltage | Larger of 20 nV and 1e−8 relative |
| Switches with a hold band, `.DC` control sweeps in both directions, and an `ON` flag at five controls | 10 nV absolute |
| Switches in two subcircuit instances, `.DC` control sweeps in both directions | 20 nV absolute |
| Linear `POLY(n)` forms of E, F, G and H sources in a subcircuit, five-point `.DC` sweep | 50 nV absolute |
| Voltage ramps into a capacitor and current ramps into an inductor, mean, RMS, minimum and maximum of the storage current or voltage | 0.5% relative |
| Off switch with the default `ROFF`, both control types | 1 nV absolute, with the 1 pS node shunt accounted for |
| CMOS follower at 13 inputs from 0.5 to 3.5 V, 52 node voltages | 0.1 µV absolute |
| Operational amplifier macromodel as a follower, nine node voltages | 1 µV absolute |
| Operational amplifier macromodel as a follower, complex AC output voltage at nine frequencies from 1 Hz to 100 MHz | 1 ppm of the magnitude per component |
| 5 V diode circuit at 27, 56 and 85 °C | 2 µV absolute and on changes from 27 °C |
| Local, sibling and global models with a nested call, four diode and four resistor operating points | 0.5 µV for diodes and 20 nV for resistors |
| Flat and subcircuit diode `.OP` with `.TEMP` at −40, 27 and 85 °C | 2 µV absolute |
| Diode at −150 °C, 1 to 5 mA | 0.2 µV absolute |
| Diode between two 100 Ω resistors, 22 terminal voltages | 0.3 µV absolute |
| Reverse diode clamp, five DC voltages, supply currents and complex AC gains | 1 µV and 1 nA absolute for DC, larger of 1e−11 and 5 ppm per gain component |
| Diode complex admittance at 1, 10 and 100 MHz with 0 or 22 Ω series resistance | Larger of 2 pS and 20 ppm per component |
| Diode recovery after drive reversal at 27 and 85 °C, 11 voltage samples per circuit | 5 µV absolute |
| Diode-connected NPN at 1 mA and 20, 60 and 100 °C | 2 µV absolute and on changes from 20 °C |
| Diode-connected NPN and PNP with `IS=1e-21`, 1 to 5 mA in magnitude | 0.5 µV absolute |
| NPN base-emitter and PNP base-collector depletion capacitance at 1 MHz | 1e−8 relative at each bias |
| NPN and PNP transit times, capacitance from each terminal current at 1 MHz | Larger of 1e−21 F and 10 ppm relative |
| NPN and PNP forward and reverse operation, nine base voltage samples per current ramp | 2 µV absolute |
| NPN and PNP Early effect, 24 loaded operating points | 25 µV absolute |
| BJT Early effect with transit times at 10 MHz, 144 terminal current components | Larger of 5 pA and 15 ppm relative |
| BJT collector ramps, 44 changes in filtered base current readout | 2 µV absolute |
| NPN and PNP Gummel points from 0.3 V to 0.9 V in both directions, two cards | Larger of 5 pA and 20 ppm relative |
| 2N3904 output curves at −40, 27 and 125 °C, base and collector voltages with a 10 Ω load | 2 µV absolute |
| BJT terminal admittances at 10 MHz with knee currents in both directions | Larger of 5 pA and 20 ppm relative |
| BJT amplifier output and input noise with base leakage | 2 ppm relative |
| BJT base current pulse beyond the knee, 40 base and collector voltages | 2 µV absolute |
| NJF and PJF amplifier output and signed AC supply current in saturation and the linear region | 1 µV absolute on DC bias and 1 ppm per AC component at 1 kHz |
| NJF and PJF gate-source and gate-drain capacitances at −40, 27 and 85 °C | 1e−7 relative at 1 MHz |
| NJF and PJF common-source amplifiers with gate-drain feedback at 27 and 85 °C | 1 ppm per gate and drain voltage component at 1 MHz |
| NJF and PJF channel, load, output and input noise at 100 Hz, 1 kHz and 10 kHz | 1 ppm relative in V/√Hz |
| Forward-biased NJF and PJF gate junctions | 2 µV absolute on DC bias and 5 ppm on AC voltage at 1 kHz |
| Strong forward gate bias at −180, −150 and 27 °C, 56 voltage samples | 2 µV absolute for DC and transient, 1 ppm relative for AC |
| NJF and PJF with `.TEMP` at −40, 85 and 125 °C | 1 µV on DC output, 1 ppm per complex gain component at 1 kHz and 10 ppm on signed gate currents |
| Current-driven MOS1 follower, DC drain and source voltages | 1 nV absolute |
| MOS1 output voltage at −20, 20, 60 and 100 °C | 1 µV absolute through 60 °C and 5 µV at 100 °C |
| MOS1 output voltage at 0, 0.5 and 1 V reverse body bias | 1 µV absolute |
| MOS1 gate and body gains at 1 Hz and 27 °C | 1 ppm relative on signed real gain |
| MOS1 with lateral diffusion and an instance multiplier, linear region and saturation | 10 nV absolute on DC bias and 1e−8 relative on real gain at 1 kHz |
| MOS1 overlap capacitances, imaginary currents at all four terminals from 1 kHz to 1 MHz | 1e−8 relative |
| MOS1 drain voltage after a finite PULSE gate ramp, both polarities with immediate and delayed starts, compared to a 1 ns maximum step | 20 µV absolute |
| MOS1 gate voltage during and after a drain ramp, eight samples per geometry and polarity | 100 nV absolute |
| MOS1 bulk junctions, 138 DC branch currents and 138 signed conductances at 1 kHz | Larger of 10 ppm and 1e−21 A or S |
| MOS1 substrate voltage under 1 mA DC and 1 µA AC drive | 1 µV absolute on bias and 1 ppm on the real AC voltage at 1 kHz |
| MOS1 body junctions at −40, 35 and 100 °C, imaginary drain, source and body currents at 1 MHz | 1e−7 relative |
| MOS1 area and sidewall capacitances with default grading and explicit overrides, 24 samples | 1e−7 relative |
| MOS1 drain and source voltages during body junction charging and discharging | 0.5 µV absolute |
| RC output voltage at 10, 100 and 1000 Hz | 1e−8 relative on each real and imaginary component |
| RC output noise inferred from `.NOISE V(out) V1 DEC 1 10 1k` at 300 K | 20 ppm relative in V/√Hz |
| 1 kΩ resistor output noise at 1 kHz with `.TEMP` at −40, 27 and 85 °C | 1 ppm relative in V/√Hz |
| RC ladder output and equivalent input noise from 10 Hz to 100 kHz | 1 ppm relative in V/√Hz or A/√Hz |
| RC ladder transfer for voltage and current inputs over the same frequencies | 1e−8 relative per complex component in V/V or V/A |
| Flat and nested E, G, F and H sources in DC, AC at 1 kHz and transient analysis | 20 nV per output component and 2 pA per AC sense current component |
| Scalar behavioral voltage and explicit series equivalent | 1 fV absolute on DC voltage and 0.1 nA on DC current and each AC current component |
| E source with a 1 µΩ load, including its signed AC branch current | 1e−8 relative per DC, AC and transient component |
| Affine voltage source with current feedback at 200 Hz | 2 nV on output voltage and 2 pA on sense current, per component |
| RLC conjugate poles, RC ladder poles and finite zero | Larger of 1e−6 rad/s and 1e−7 relative per component |
| Netlist `.PZ` with grounded voltage or current input and a differential RC network | Larger of 1e−6 rad/s and 1e−7 relative per component |
| Biased diode RC pole | Larger of 1e−6 rad/s and 100 ppm relative per component |
| Biased diode second and third harmonic amplitudes and THD at 100 Hz, 1 kHz and 10 kHz | 100 ppm relative |
| Diode `.DISTO` with LIN, DEC and OCT sweeps and explicit `DISTOF1` sources | 1e−12 relative on frequency and 100 ppm on each harmonic peak amplitude |
| NJF and PJF `.DISTO` in saturation and the ohmic region | 1e−12 relative on frequency and 1 ppm on each harmonic peak amplitude |
| RC voltage after charging for 1 ms | 0.1 mV absolute |
| Single RC and RL charging and discharge with a coarse `.TRAN 1u 10u UIC`, 16 voltages | 1 µV absolute |
| Series RLC with `.TRAN 1u 12u UIC`, endpoint `V(out)` and `I(L1)` | 3 µV and 3 nA absolute |
| RC and RL startup in `.TRAN` with and without `UIC`, 96 voltage samples | 5 µV absolute |
| Node voltages specified by `.IC`, two `.OP` and 40 transient samples | 10 nV for `.OP`, 5 µV for `.TRAN` |
| Reverse-biased diode with `.IC`, `UIC` and 500 Ω series resistance, four terminal voltages | 10 nV absolute |
| Delayed sine with 30° initial phase, one `.OP` and ten transient samples | 10 nV for `.OP`, 1 µV for `.TRAN` |
| Damped sine with a 1 µs decay time, four capacitor voltages each for current drive and a delayed RC response | 10 µV absolute |
| Diode, NPN and NJF startup with and without `UIC`, 42 voltage samples | 2 µV absolute |
| MOS1 drain, JFET gate and BJT base charge sharing with `UIC`, 54 voltage samples | 100 nV absolute |
| NPN and PNP base voltage during and after a 100 ns ramp, six samples per circuit | 2 µV absolute |
| Graded BJT junctions crossing the forward-bias boundary, 17 transient samples | 2 µV absolute |
| NJF and PJF charge redistribution at 27 and 85 °C, eight gate samples per circuit | 5 µV absolute |
| Diode-clamped RC pulse, 7 samples during charging, clamping and discharge | 10 µV absolute |
| Antiparallel diode clipper, 12 samples with ±10 V drive | 10 µV absolute |
| Two coupled 1 mH windings, `K={0.5 + 0.3}`, real and imaginary secondary voltage at 1 kHz | 20 pV absolute |
| UIC with two 1 mH windings, `K=±0.99`, loaded and shorted, four voltages and currents per case | 5 µV and 5 nA absolute |
| Two coupled 1 mH windings with 10 Ω resistors, 6 samples | 5 µV absolute |

The linear tests allow for SPICECraft's 1 pS node shunts. The semiconductor tests
allow for solver convergence tolerances and small differences in the physical
constants used for thermal voltage. The RC noise test sets ngspice to 26.85 °C to
match SPICECraft's 300 K default. The charging test starts with a discharged
1 µF capacitor, uses ngspice's `uic` option and compares the endpoint despite the
two integrators choosing different time grids.

## Known differences

This list gives the cases in which SPICECraft and ngspice 44.2 read the same deck in a
different way or give a different result. Each deck ran in both programs. "SPICECraft"
means the default mode, unless the text names strict mode. For ngspice, add a title line
before each deck, except for the first one. Put the analysis, the `print` commands and the
measurements in a `.control` block. In batch mode without this block, ngspice does not give
the value for some decks, such as those with `.AC`, `.NOISE` or `.MEAS DC`.

An issue number means that a later version can change this behavior. Faults that
make SPICECraft give a wrong result in strict mode, such as a time step that is too long for
a small signal, are in the [known wrong results](CHANGELOG.md#known-wrong-results).

### Text of a deck

- **First line.** ngspice always reads it as the title. SPICECraft accepts a card there
  ([rules](README.md#the-first-line)). Here the first line below is the first line of the
  file. SPICECraft: 6 V. ngspice: 0 V.

  ```spice
  V1 in 0 9
  R1 in o 1k
  R2 o 0 2k
  .op
  ```

- **`//` in a name.** ngspice ends the card there and stops with an error. SPICECraft
  needs a space before a comment ([rules](ANALYSES.md#cards-comments-and-node-lists)).
  SPICECraft: 2 V. ngspice: error.

  ```spice
  V1 a//b 0 3
  R1 a//b o 1k
  R2 o 0 2k
  .op
  ```

- **Suffix `a`.** ngspice reads `a` as 1e-18. The default mode of SPICECraft ignores it
  with a warning, strict mode refuses it
  ([#167](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/167)). SPICECraft: 5 V.
  ngspice: 5e-18 V.

  ```spice
  V1 a 0 5A
  R1 a 0 1k
  .op
  ```

- **`mil` in braces on most cards.** SPICECraft reads 25.4 µm everywhere. ngspice reads
  `2mil` as 2e-3 in braces on this card ([which
  cards](ANALYSES.md#numbers-and-expressions)). SPICECraft: 50.8 nV. ngspice: 2.00 µV.

  ```spice
  V1 a 0 1
  R1 a o 1k
  R2 o 0 {2mil}
  .op
  ```

- **Order of powers.** SPICECraft reads `2^(3^2)`, ngspice `(2^3)^2`. Strict mode asks for
  parentheses. SPICECraft: 512 V. ngspice: 64 V.

  ```spice
  V1 a 0 {2^3^2}
  R1 a 0 1k
  .op
  ```

- **Negative number raised to an odd power.** SPICECraft keeps the sign. ngspice uses the
  magnitude, also in B sources. SPICECraft: −8 V. ngspice: 8 V.

  ```spice
  V1 a 0 {(-2)^3}
  R1 a 0 1k
  .op
  ```

- **Negative number raised to a fraction.** SPICECraft refuses it. ngspice uses the
  magnitude. SPICECraft: error. ngspice: 1.414 V.

  ```spice
  V1 a 0 {(-2)^0.5}
  R1 a 0 1k
  .op
  ```

- **Sign before a name and a power.** ngspice reads `2*-x^2` as `2/x^2` in a parameter.
  Strict mode asks for parentheses ([more forms](ANALYSES.md#numbers-and-expressions)).
  SPICECraft: 18 V. ngspice: 0.2222 V.

  ```spice
  .param x=3
  V1 a 0 {2*-x^2}
  R1 a 0 1k
  .op
  ```

- **Sign after an operator.** SPICECraft reads `(2^(-x))+1`. In a parameter, ngspice reads
  `2^x-1`. Strict mode asks for parentheses. SPICECraft: 1.25 V. ngspice: 3 V.

  ```spice
  .param x=2
  V1 a 0 {2^-x+1}
  R1 a 0 1k
  .op
  ```

- **`pwr()` of a negative number in a parameter.** SPICECraft gives `a^b`. ngspice gives
  the magnitude. SPICECraft: −8 V. ngspice: 8 V.

  ```spice
  V1 a 0 {pwr(-2,3)}
  R1 a 0 1k
  .op
  ```

- **`pwr()` of a negative number in a B source.** SPICECraft gives `a^b`. ngspice gives
  the magnitude with the sign of `a`. In SPICECraft this function is `pwrs()`. SPICECraft:
  4 V. ngspice: −4 V.

  ```spice
  B1 a 0 V=pwr(-2,2)
  R1 a 0 1k
  .op
  ```

- **`.OPTIONS`** and other cards such as `.NODESET`. The default mode ignores the card
  with a warning, strict mode refuses it
  ([#169](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/169)). SPICECraft: 1e-11
  V. ngspice: 0.5 V.

  ```spice
  .options gmin=1m
  V1 a 0 1
  D1 b a DX
  R1 b 0 1k
  .model DX D(IS=1e-14)
  .op
  ```

- **Cards after `.END`.** ngspice reads them, and so does the default mode, with a
  warning. Strict mode stops at `.END`. SPICECraft in strict mode: 0.5 V. SPICECraft in
  the default mode and ngspice: 0.3333 V.

  ```spice
  V1 x 0 1
  R1 x y 1k
  R2 y 0 1k
  .op
  .end
  R3 y 0 1k
  ```

- **Undeclared model of a diode, bipolar transistor or MOSFET.** The default mode uses the
  default values, with a warning. Strict mode and ngspice stop. For a JFET or a switch, both
  modes stop, as ngspice does. SPICECraft: 0.6294 V. ngspice: error.

  ```spice
  V1 a 0 1
  R1 a o 1k
  D1 o 0 Unknown
  .op
  ```

- **Parentheses around the nodes of a diode.** ngspice does not find the model after them
  ([grouped nodes](#grouped-nodes)). SPICECraft: 0.3706 V. ngspice: error.

  ```spice
  V1 a 0 1
  D1 (a b) DX
  R1 b 0 1k
  .model DX D(IS=1e-14)
  .op
  ```

### Subcircuits

- **Pin named `gnd`.** ngspice connects it to node 0. In the default mode of SPICECraft it
  is an ordinary pin, with a warning. Strict mode refuses the call. SPICECraft: 7.5 V.
  ngspice: 6 V.

  ```spice
  V1 in 0 12
  V2 g 0 3
  X1 in g cell
  .subckt cell a gnd
  R1 a m 1k
  R2 m gnd 1k
  .ends
  .op
  ```

- **Call value that uses a name of the called definition.** SPICECraft uses the value of
  the caller ([parameters](ANALYSES.md#subcircuit-parameters)). SPICECraft: 0.6667 V.
  ngspice: 0.9231 V.

  ```spice
  V1 a 0 1
  R1 a p 1k
  X1 p 0 cellb
  .subckt cellb p n
  .param w=1k
  X2 p n cell r={2*w}
  .ends
  .subckt cell p n r=5k w=6k
  R1 p n {r}
  .ends
  .op
  ```

- **`M` on a call.** SPICECraft refuses it if the definition does not declare `M`. ngspice
  multiplies the cell. SPICECraft: error. ngspice: 2.667 V.

  ```spice
  V1 in 0 4
  X1 in a cell M=2
  R2 a 0 1k
  .subckt cell p n
  R1 p n 1k
  .ends
  .op
  ```

- **Mixed commas and spaces on a call.** SPICECraft connects the nodes in order.
  SPICECraft: `b` 0.5 V, `c` 0.75 V. ngspice: `b` 0.5 V, `c` 0 V.

  ```spice
  V1 a 0 1
  R1 b 0 1k
  R2 c 0 3k
  X1 (a,b c) cell
  .subckt cell (x,y,z)
  R1 x y 1k
  R2 x z 1k
  .ends
  .op
  ```

### Cards and functions that SPICECraft refuses

Later versions are planned to read `.GLOBAL` ([#169](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/169)), `.IF` ([#170](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/170)), and nonlinear
`POLY` and table sources ([#176](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/176)).

- **Transmission lines** (`T` and `O` cards). SPICECraft: error. ngspice: 0.5 V.

  ```spice
  V1 in 0 1
  Rs in a 50
  T1 a 0 b 0 Z0=50 TD=1n
  RL b 0 50
  .op
  ```

- **`pwl()` in a B source.** ngspice interpolates between the points. Neither program
  knows `table()`. SPICECraft: error. ngspice: 5 V.

  ```spice
  V1 s 0 0.5
  B1 o 0 V=pwl(V(s),0,0,1,10)
  R1 o 0 1k
  .op
  ```

- **`pow()`.** Use `^`. SPICECraft: error. ngspice: 9 V.

  ```spice
  V1 a 0 {pow(3,2)}
  R1 a 0 1k
  .op
  ```

- **`.IF`.** SPICECraft: error. ngspice: 4 V.

  ```spice
  V1 a 0 6
  R1 a o 1k
  .if (1==0)
  R2 o 0 1k
  .else
  R3 o 0 2k
  .endif
  .op
  ```

- **`.GLOBAL`.** SPICECraft: error. ngspice: 2.5 V.

  ```spice
  .global vdd
  V1 vdd 0 5
  X1 o cell
  R9 o 0 1k
  .subckt cell o
  R1 vdd o 1k
  .ends
  .op
  ```

- **Nonlinear `POLY`.** SPICECraft: error. ngspice: 6 V.

  ```spice
  V1 a 0 2
  E1 o 0 POLY(1) a 0 0 1 1
  R1 o 0 1k
  .op
  ```

- **`POLY(1)` with one coefficient.** SPICE2 reads a gain, ngspice a constant ([linear
  forms](ANALYSES.md#polyn-sources)). SPICECraft: error. ngspice: 3 V.

  ```spice
  V1 a 0 2
  E1 o 0 POLY(1) a 0 3
  R1 o 0 1k
  .op
  ```

- **Negative capacitor or inductor.** SPICECraft: error. ngspice: 0.7170 + j0.4505 V.

  ```spice
  V1 a 0 AC 1
  R1 a o 1k
  C1 o 0 -1u
  .ac lin 1 100 100
  ```

- **Resistor of zero ohm.** ngspice replaces it by 1 pΩ, with a warning. SPICECraft:
  error. ngspice: 1 V.

  ```spice
  V1 a 0 1
  R1 a o 0
  R2 o 0 1k
  .op
  ```

- **Coupling outside −1 to 1.** ngspice calculates with a warning. SPICECraft: error.
  ngspice: 1.168 + j0.189 V.

  ```spice
  V1 in 0 AC 1
  R1 in p 1
  L1 p 0 1m
  L2 s 0 1m
  R2 s 0 1k
  K1 L1 L2 1.2
  .ac lin 1 1k 1k
  ```

- **`.NOISE` with a negative resistor** ([negative
  resistors](ANALYSES.md#negative-resistors)). SPICECraft: error. ngspice: 4.986 nV/√Hz.

  ```spice
  V1 in 0 AC 1
  R1 in o 1k
  R2 o 0 -3k
  .noise V(o) V1 lin 1 1k 1k
  ```

### Device models

- **Default values of a MOSFET** ([all default values](ANALYSES.md#default-values),
  [#167](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/167)). SPICECraft: 4.831
  V. ngspice: 4.960 V.

  ```spice
  V1 d 0 5
  VG g 0 2
  R1 d o 1k
  M1 o g 0 0 MM
  .model MM NMOS
  .op
  ```

- **Default `IS` of a bipolar transistor.** 1e-15 A in SPICECraft, 1e-16 A in ngspice
  ([#167](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/167)). SPICECraft: 0.5953
  V. ngspice: 0.6549 V.

  ```spice
  I1 0 b 10u
  Q1 b b 0 QX
  .model QX NPN
  .op
  ```

- **Reverse voltage of diodes in series.** SPICECraft has 1 pS from each node to ground,
  ngspice 1 pS across each junction. The node between two blocking diodes is therefore
  different. Add a large resistor across each diode to define the voltage
  ([#163](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/163)). SPICECraft: −7.49
  mV. ngspice: −2.5 V.

  ```spice
  V1 a 0 -5
  D1 a m DX
  D2 m 0 DX
  .model DX D(IS=1e-14)
  .op
  ```

- **Current source without a DC path.** SPICECraft uses the 1 pS from the node to ground.
  ngspice reports a singular matrix and a small voltage. Neither value is physical: the
  circuit needs a path to ground
  ([#159](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/159)). SPICECraft: 1e9 V.
  ngspice: 10 V, with warnings.

  ```spice
  I1 0 a 1m
  C1 a 0 1n
  .op
  ```

- **Body transconductance under forward bias.** For a body voltage above the source,
  SPICECraft uses the slope of its DC curve, 1.624e-4 S. The AC value of ngspice does not
  match its own DC curve, which has the same slope as SPICECraft. SPICECraft: −1.624e-4 A.
  ngspice: −2.436e-4 A.

  ```spice
  VD d 0 5
  VG g 0 2
  VB b 0 0.4 AC 1
  M1 d g 0 b MM W=10u L=1u
  .model MM NMOS(VTO=1 KP=20u GAMMA=1 PHI=.6 IS=0)
  .ac lin 1 1k 1k
  .meas ac i FIND IR(VD) AT=1k
  ```

- **Body junction near three thermal voltages of reverse bias.** The current of ngspice
  has a jump there ([level 1 MOSFETs](#level-1-mosfets)). From −77.4 mV to −77.8 mV,
  SPICECraft changes from 1.8998 nA to 1.9013 nA, ngspice from 1.8998 nA to 2.0002 nA.

  ```spice
  VB b 0 0
  M1 0 0 0 b MM W=10u L=1u
  .model MM NMOS(VTO=1 IS=1n)
  .dc VB -77.4m -77.8m -.4m
  .meas dc i1 FIND I(VB) AT=-77.4m
  .meas dc i2 FIND I(VB) AT=-77.8m
  ```

- **Depletion MOSFET.** The default mode uses the magnitude of `VTO`, with a warning. This
  result is wrong. Strict mode refuses the model
  ([threshold](ANALYSES.md#mosfet-threshold),
  [#167](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/167)). SPICECraft: 5 V.
  ngspice: 4 V.

  ```spice
  V1 d 0 5
  R1 d o 10k
  M1 o 0 0 0 MM W=10u L=1u
  .model MM NMOS(VTO=-1 KP=20u)
  .op
  ```

- **`VTO` and `VT0` together.** The default mode uses `VTO`, with a warning. ngspice uses
  the last one. SPICECraft: 4 V. ngspice: 2.75 V.

  ```spice
  V1 d 0 5
  VG g 0 2
  R1 d o 10k
  M1 o g 0 0 MM W=10u L=1u
  .model MM NMOS(VTO=1 VT0=0.5 KP=20u)
  .op
  ```

- **`TEMP` on a MOSFET card.** The default mode ignores it, with a warning, so this result
  is wrong. Strict mode refuses it. SPICECraft: 4 V. ngspice: 4.21 V.

  ```spice
  V1 d 0 5
  VG g 0 2
  R1 d o 10k
  M1 o g 0 0 MM W=10u L=1u TEMP=125
  .model MM NMOS(VTO=1 KP=20u)
  .op
  ```

- **Series resistances of a bipolar transistor.** The default mode ignores `RB`, `RC` and
  `RE`, with a warning, so this result is wrong. Strict mode refuses them
  ([#164](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/164)). SPICECraft: 0.0232
  V. ngspice: 2.117 V.

  ```spice
  V1 v 0 5
  R1 v c 1k
  V2 b 0 .8
  Q1 c b 0 QM
  .model QM NPN(IS=1e-15 BF=100 RB=1k RE=10 RC=10)
  .op
  ```

- **Area of a diode or bipolar transistor.** The default mode does not use it, with a
  warning, so this result is wrong. Strict mode refuses it
  ([#165](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/165)). SPICECraft: 0.6929
  V. ngspice: 0.5745 V.

  ```spice
  V1 a 0 5
  R1 a d 1k
  D1 d 0 DM AREA=100
  .model DM D
  .op
  ```

- **Switch exactly at its threshold.** It is open in SPICECraft and closed in ngspice
  ([switches](ANALYSES.md#switches),
  [#157](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/157)). SPICECraft: 1 nV.
  ngspice: 0.999 V.

  ```spice
  V1 in 0 1
  S1 in o 0 0 SX
  R1 o 0 1k
  .model SX SW
  .op
  ```

- **`ON` on a `W` switch.** ngspice ignores it
  ([hysteresis](ANALYSES.md#switch-hysteresis)). SPICECraft: 0.5 V. ngspice: 1 nV.

  ```spice
  V1 in 0 1
  VC c 0 0
  W1 in o VC SX ON
  R1 o 0 1k
  .model SX CSW(RON=1k IT=0 IH=1m)
  .op
  ```

### Sources

- **Behavioral voltage source.** It has 1 µΩ in series in SPICECraft and none in ngspice
  ([controlled sources](#controlled-sources)). SPICECraft: 1 µV. ngspice: 2 µV.

  ```spice
  B1 o 0 V=2u
  R1 o 0 1u
  .op
  ```

- **`PULSE` edges of zero length.** They are jumps in SPICECraft. ngspice uses `TSTEP` for
  each edge ([#167](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/167)).
  SPICECraft: 1 V. ngspice: 0.5 V.

  ```spice
  V1 a 0 PULSE(0 1 1u 0 0 2u 6u)
  R1 a 0 1k
  C1 a 0 1p
  .tran 1u 5u
  .meas tran v FIND V(a) AT=1.5u
  ```

- **`PULSE` width of zero.** The pulse has no flat part in SPICECraft. ngspice uses
  `TSTOP` as the width. SPICECraft: 0 V. ngspice: 1 V.

  ```spice
  V1 a 0 PULSE(0 1 1u 1u 1u 0 10u)
  R1 a 0 1k
  .tran 1u 5u
  .meas tran v FIND V(a) AT=4u
  ```

- **`SIN` frequency of zero.** It is zero hertz in SPICECraft. ngspice uses `1 / TSTOP`.
  If the frequency is omitted, SPICECraft stops with an error. SPICECraft: 0 V. ngspice: 1
  V.

  ```spice
  V1 a 0 SIN(0 1 0)
  R1 a 0 1k
  .tran 1u 1m
  .meas tran v FIND V(a) AT=.25m
  ```

- **`AC` without a magnitude.** SPICECraft: error. ngspice: 0.5 V.

  ```spice
  V1 a 0 AC
  R1 a o 1k
  R2 o 0 1k
  .ac lin 1 1k 1k
  ```

- **Source without a value.** ngspice uses 0. SPICECraft does not read this form, `SINE`,
  `EXP`, `SFFM` or a waveform without parentheses
  ([#168](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/168)). SPICECraft: error.
  ngspice: 0 V.

  ```spice
  V1 a 0
  R1 a 0 1k
  .op
  ```

- **`PWL` points out of order.** The default mode sorts them by time, with a warning.
  Strict mode refuses them. ngspice keeps the order, with a warning. SPICECraft: 5 V.
  ngspice: 1 V.

  ```spice
  V1 a 0 PWL(0 0 2u 2 1u 5 3u 3)
  R1 a 0 1k
  .tran .1u 3u
  .meas tran v FIND V(a) AT=1u
  ```

### Analyses and measurements

- **Several analysis cards.** The default mode runs only the first one, with a warning.
  Strict mode refuses the deck. ngspice runs all
  ([#171](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/171)). SPICECraft: only
  the `.OP` result. ngspice: both results.

  ```spice
  V1 in 0 6
  R1 in o 1k
  R2 o 0 1k
  .op
  .tran 1u 10u
  ```

- **Output resistance of `.TF` with a current output**
  ([method](#current-output-transfer-functions)). SPICECraft: 2.8 kΩ. ngspice: 1e20 Ω.

  ```spice
  V1 in 0 6
  R1 in a 1k
  R2 a b 2k
  VS b 0 0
  R3 a 0 4k
  .tf I(VS) V1
  ```

- **Temperature of `.NOISE`.** It is 300 K in SPICECraft if the deck does not set it, and
  27 °C (300.15 K) in ngspice ([noise](ANALYSES.md#ac-and-noise)). SPICECraft: 2.8782
  nV/√Hz. ngspice: 2.8789 nV/√Hz.

  ```spice
  V1 in 0 AC 1
  R1 in o 1k
  R2 o 0 1k
  .noise V(o) V1 lin 1 1k 1k
  ```

- **Current in `.MEAS AC`.** `I(V1)` is the magnitude in SPICECraft and the real part in
  ngspice. Use `IR(V1)` for the real part ([AC branch
  currents](ANALYSES.md#ac-branch-currents)). SPICECraft: 0.7825 mA. ngspice: −0.6123 mA.

  ```spice
  V1 in 0 AC 1
  R1 in m 1k
  C1 m 0 1u
  .ac lin 3 100 300
  .meas ac i FIND I(V1) AT=200
  ```

- **Crossing in the first interval of an AC sweep**
  ([measurements](#dc-ac-and-transient-measurements)). Linear interpolation of the samples
  gives 14.78 Hz. SPICECraft: 14.78 Hz. ngspice: −86.99 Hz.

  ```spice
  V1 in 0 AC 1
  R1 in o 1k
  C1 o 0 1u
  .ac dec 1 10 10k
  .meas ac f WHEN VM(o)=.99 FALL=1
  ```

- **`RMS` and `INTEG` on a falling DC sweep with limits**
  ([measurements](#dc-ac-and-transient-measurements)). SPICECraft: 0.9760 V and −1.7233
  V². ngspice: error for `RMS`, 0 for `INTEG`.

  ```spice
  V1 in 0 0
  R1 in o 1k
  R2 o 0 2k
  .dc V1 4 -4 -.5
  .meas dc r RMS V(o) FROM=-1.8 TO=2.9
  .meas dc i INTEG V(o) FROM=-1.8 TO=2.9
  ```

- **Sign of `DISTOF1` on a current source**
  ([distortion](#poles-zeros-and-harmonic-distortion)). Here both sources drive the diode
  in the same direction in SPICECraft and cancel in ngspice. Second harmonic in
  SPICECraft: 4.179 µV. ngspice: 0 V.

  ```spice
  V1 in 0 .6 DISTOF1 1m
  I1 0 o DC 0 DISTOF1 1u
  R1 in o 1k
  D1 o 0 DX
  .model DX D(IS=1e-14)
  .disto dec 1 100 100
  .print disto V(o)
  ```

- **Reverse transit time `TR` in `.DISTO`** ([transit times](#bjt-transit-times)). Second
  harmonic in SPICECraft: 1.411 µV. ngspice: 0.879 µV. With `TR=0` both give 1.161 µV.

  ```spice
  VB b 0 0 DISTOF1 1m
  R0 b bb 1k
  VC c 0 -.65
  Q1 c bb 0 QX
  .model QX NPN(IS=1e-15 BF=100 BR=1 TR=10n)
  .disto dec 1 10meg 10meg
  .print disto V(bb)
  ```

- **Junction at the start of a `UIC` run.** SPICECraft starts with the full source voltage
  across the junction ([integration methods](ANALYSES.md#integration-methods),
  [#163](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/163)). First value in
  SPICECraft: 5 V. ngspice: 0.812 V.

  ```spice
  V1 in 0 5
  C1 in b 100p
  D1 b 0 DX
  .model DX D(IS=1e-14 TT=1n)
  .tran .01n 10n UIC
  .meas tran v MAX V(b)
  ```

- **`IC=` on a capacitor beside a device capacitance.** SPICECraft holds the given voltage
  at the start. ngspice shares the charge ([startup](#transient-comparisons)). SPICECraft:
  0.05 V. ngspice: 0.2674 V.

  ```spice
  Vg g 0 .4
  I1 0 d 1u
  R1 d 0 1meg
  M1 d g 0 0 MM W=10u L=1u
  Cfix d 0 3p IC=.05
  .ic V(d)=.1
  .model MM NMOS(VTO=.7 CGDO=1u CBD=10p MJ=0)
  .tran .1n 100n 0 .1n UIC
  .meas tran v FIND V(d) AT=0
  ```

## Current-output transfer functions

The [current-output tests](spice-core/tests/ngspice_reference/tf_current.rs)
measure current from the positive to the negative terminal of a voltage
source. A floating zero-volt sensor sits in the 2 kΩ branch of a parallel
2 kΩ and 4 kΩ load behind a 1 kΩ series resistor. The gain is 1/3500 A/V
for voltage drive and 2/3 A/A for current injected at the input. Reversing
either source reverses the gain. Reversing both restores the original sign.

The first ngspice run supplies the gain and input resistance. For a
distinct current output, ngspice 44.2 reports `1e20` Ω on the passive
divider and a positive resistance on the negative-conductance circuit.
To measure output resistance, a second run uses `.TF I(Vsense) Vsense`
and reads `vsense#input_impedance`. This drives the sense port while
keeping the original source at its DC bias with zero incremental drive.
The divider gives 2.8 kΩ with the voltage input shorted and 6 kΩ with
the current input open. The active circuit gives −1 kΩ and −500 Ω.

When the input and output are the same voltage source, both port
resistances are equal and the current gain is their negative reciprocal.
The diode circuit uses a 0.1 V sense voltage, which sets the operating
point together with the 0.7 V input. Both ports see approximately
1.782 kΩ including the diode's dynamic resistance.

## DC resistance and temperature sweeps

Both simulators run the same `.DC` cards. The tests read ngspice's
`res-sweep` and `temp-sweep` vectors and check every output voltage.
The rising sweeps land on their stop values. The descending sweeps end at
the last full step before the specified bound.

| Directive | Expected samples |
|---|---|
| `.DC R1 250 3.25k 1k` | 250, 1250, 2250, 3250 Ω |
| `.DC R1 3k 100 -800` | 3000, 2200, 1400, 600 Ω |
| `.DC TEMP -40 80 40` | −40, 0, 40, 80 °C |
| `.DC TEMP 100 -20 -35` | 100, 65, 30, −5 °C |

The divider uses a 9 V supply and a fixed 2 kΩ lower resistor. The diode
receives 1 mA and has `TNOM=20`. After each sweep, SPICECraft must reproduce
the original operating point with `R1=1k` or `.TEMP 37` respectively.

## Resistor temperature coefficients

The tests use `R = Rnom × (1 + TC1 × ΔT + TC2 × ΔT²)`, with
`ΔT = TEMP − TNOM`. The divider has a 9 V supply and a fixed 2 kΩ lower
resistor. At −40, 20 and 85 °C the upper 1 kΩ resistor uses either inline
coefficients or `.MODEL hot R(TC1=.002 TC2=5u TNOM=20)`. The cases check
the `TC` alias for `TC1`, both orders of the model and resistance fields,
and individual overrides including explicit zeros. With the unmodified
model the upper resistance reaches 1151.125 Ω at 85 °C.

Two nested sweeps vary `TEMP` and nominal resistance in both orders. Each
point must match the divider equation within 10 nV. A separate divider
gives the lower resistor its own `TC1=-.001 TC2=2u`. To check derivatives
with respect to the nominal values, the tests compare SPICECraft `.SENS`
with centered ngspice DC differences using ±0.01 Ω at fixed temperature.

Finally, a 1 µF capacitor replaces the lower resistor. At each decade from
10 Hz through 100 kHz the tests compare both components of the complex
gain, the output voltage noise and the equivalent input voltage noise.

## Temperature steps

A 5 V supply drives the same 1 kΩ `hot` model, a diode with `TNOM=35`
and 22 Ω series resistance, and a fixed 100 Ω sense resistor. SPICECraft
steps through 85, −40, 20 and 85 °C from a prepared netlist with four
workers requested. The two 85 °C rows must be identical. Since ngspice
44.2 lacks `.STEP`, each reference uses a fresh `.TEMP` and `.OP` run.
The test compares diode voltage and supply current, then checks the
voltage across the feed resistor against the sense current times its
temperature-adjusted resistance to within 5 nV.

## Nested DC sweeps

The first target in each `.DC` card varies fastest. Both tests check the
coordinates and output at every row, count all 12 rows and confirm that
SPICECraft restores the original operating point.

- `.DC R1 3k 200 -800 V1 5 1 -2` sweeps the upper divider resistor through
  3000, 2200, 1400 and 600 Ω at each of 5, 3 and 1 V. The next step would
  cross the 200 Ω bound. Each output must also match the ideal divider
  voltage within 10 nV.
- `.DC Vce 0 1.6 .5 Ibase 10u 30u 10u` traces an NPN transistor at base
  currents of 10, 20 and 30 µA. Each curve covers 0, 0.5, 1 and 1.5 V.
  A zero-volt sensor measures the base drive in ngspice. A current-controlled
  voltage source in SPICECraft converts collector current to 1 V per mA for
  comparison with ngspice's `−I(Vce)`, including the negative current at
  zero collector voltage.

## Parameter steps

ngspice 44.2 does not implement `.STEP`. For each step, the test starts a
fresh ngspice process, omits `.STEP` and sets `.PARAM trim` to that value.
All downstream expressions stay intact. SPICECraft runs the complete sweep
from a prepared netlist after discarding the original text. The tests check
the step coordinates and confirm that the nominal bias and temperature
remain unchanged.

- From −1 to 1 in steps of 0.5, `trim` sets `slope = trim − 0.5` and
  `gain = 2 × slope`. Those parameters drive independent voltage and current
  sources and set the gains of E, G, F and H sources. Six node voltages per
  step check the drive levels and the signs of the controlled outputs.
- A descending sweep overrides the nominal expression `trim = offset + 0.25`
  with 2, 1, 0 and −1. The derived ambient temperature takes values of 60,
  35, 10 and −15 °C. The upper divider resistor changes its nominal value
  and both temperature coefficients at every step.

Three model tests use five integer values of `trim` from −2 to 2.

- Two diodes share a model whose saturation current falls from 60 fA to
  20 fA and whose series resistance rises from 0 to 40 Ω. The first drive
  rises from 0.4 to 2 mA, while the second stays at 1 mA to isolate the
  model change.
- A 10 µA source drives the base of an NPN with a 1 kΩ collector load.
  Only the model depends on the stepped parameter. The tests compare base
  and collector voltages as `BF` rises from 20 to 60 and `VAF` from 35 to
  115 V.
- At 85 °C, two dividers share a resistor model with `TNOM=20`. A descending
  sweep changes both coefficients. An explicit `TC1=0` on one resistor
  leaves that divider sensitive only to the quadratic term.

## DC, AC and transient measurements

The waveform tests run SPICECraft netlists with `.MEAS` cards and the corresponding
ngspice `meas` control commands. The commands expose named results with
about seven significant digits. The tolerance also covers small differences
in numerical integration.

The DC divider has equal resistors. Sweeping from −4 to 4 V in both
directions checks signed coordinates, `FIND AT`, `WHEN`, `FIND WHEN` and
the direction of crossings between samples. With a 1/64 V step, the tests
compare `AVG`, `MAX`, `MIN`, `PP`, `RMS` and `INTEG` over the interval from
−2 to 3 V and a full descending sweep from 3 to −2 V. Only the integral
changes sign, from 1.25 to −1.25 V².

The 1 kΩ, 1 µF filter uses 1 Hz steps for the same six statistics over
100 to 1100 Hz and within a 200 to 1000 Hz window. A separate
`.AC DEC 2 10 10k` sweep checks interpolation at 150 Hz and at threshold
crossings. The tests interpolate magnitude, real and imaginary parts,
principal phase in radians and decibels separately, using frequency in Hz.
For magnitude they compare both SPICECraft `V` and `VM` with ngspice `VM`.

The [branch-current tests](spice-core/tests/ngspice_reference/meas_current.rs)
check a series RLC circuit with a zero-volt sensor. At 300 Hz the sensor
and inductor carry 0.483587 + j0.747436 mA. Current through the supply has
the opposite sign. In ngspice 44.2, `.MEAS AC` reads `I(Vsense)` as the
real component. SPICECraft reads both `I` and `IM` as magnitude, giving
0.890234 mA. The tests use ngspice's `mag`, `real`, `imag`, `ph` and `db`
on the complex current vectors to check magnitude, `IR`, `II`, `IP` in
radians and `IDB` in dB relative to 1 A. Applying `meas` to these projected
vectors checks interpolation at 250 Hz, extrema, a windowed average and
crossings between current and voltage traces.

For DC and transient measurements, both simulators read `I` as signed
current into the first terminal. A zero-volt sensor and a 1 H inductor
sit between two 1 kΩ resistors. In the ascending DC sweep the sensor
current rises through 0.68 mA at 1.36 V while the supply current falls
through −0.68 mA. A separate descending sweep checks the branch currents
of voltage-controlled and current-controlled voltage sources.

The transient drive ramps from 0 to 4 V in 1 ms, then to −2 V and back
to 2 V over the next two milliseconds. After one RL time constant
(0.5 ms), the supply current is −1/e mA. The inductor current reaches
0.6 mA about 168.75 µs after the input crosses 2 V. Reversing the
`TRIG` and `TARG` events and using the opposite supply current gives
the same delay with a negative sign.

`MAX_AT` and `MIN_AT` return the sweep coordinate, frequency or time of
an extremum. On a constant DC reference, both simulators choose the last
tied sample in sweep order. Within the −2 to 3 V window, this gives 3 V
on the ascending sweep and −2 V on the descending sweep. The filter's
imaginary voltage reaches its sampled minimum at 159 Hz, close to the
continuous minimum at 1/(2πRC) ≈ 159.155 Hz. A piecewise-linear drive
through an equal-resistor divider places the global maximum and minimum
at 3 and 4 ms. Restricting the interval to 0.5–2.3 ms selects the earlier
extrema at 1 and 2 ms.

Two other ngspice 44.2 behaviors affect the comparisons.

- In the first AC interval, `WHEN VM(out)=.99 FALL=1` reported 26.9451 Hz.
  Linear interpolation of the raw magnitudes gives 20.0941 Hz. The test
  uses those raw samples to check crossing frequency and phase.
- For a descending DC sweep with explicit bounds, `RMS` failed and `INTEG`
  returned zero in the divider example. With 0.5 V steps and bounds of
  −1.8 and 2.9 V, ngspice reported −1.5 and 2.5 V for `MIN_AT` and `MAX_AT`.
  SPICECraft includes the interpolated endpoints and returns the bounds.
  The reference statistics use bounds on the grid and a full descending
  sweep for RMS and integral.

### Derived measurements

The `.MEAS PARAM` tests send both simulators identical measurement cards.
The tests read the named values in ngspice's batch report because its
`meas` control command does not expose these formulas as scalar vectors.
The 5 ppm tolerance allows for rounding to six significant digits. Each
formula uses earlier results, and each report includes a global `.PARAM`.

- A DC sweep measures the output of a 1 kΩ and 2 kΩ divider at −2 and 4 V
  input. The output difference is 4 V. Dividing by the 6 V input span
  gives a gain of 2/3, so a 5 V input produces 10/3 V.
- A series RLC circuit with 50 Ω, 1 mH and 250 nF has two half-power
  crossings. Their difference gives a bandwidth of 7957.75 Hz. Their
  geometric mean gives a center frequency of 10065.84 Hz. The report
  divides the center by the bandwidth for a quality factor of 1.26491
  and by the nominal 10 kHz for a ratio of 1.00658.
- An RC filter with a 1 µs time constant receives a pulse with 100 ns
  edges. The rising delay comes from two `WHEN` times. The falling delay
  uses `TRIG` and `TARG`. Their average is about 693.54 ns, or 0.69354
  time constants. The analytical check allows 2 ps on each delay and
  accounts for the residual charging error when the falling edge starts.

## Forward-biased junctions

Newton voltage limiting controls the steps toward a solution. These tests
check operating points where a fixed cap on the final junction voltage or
the exponential argument would change the result.

- With `IS=1e-21 BF=100` and the base and collector tied together, 1 to 5 mA
  drives the NPN base above 1 V. Reversing the current drives the PNP base
  below −1 V. The current includes both the forward transport current and
  the base current.
- At −150 °C a diode with nominal `IS=1e-14` needs 0.952 to 0.969 V for
  the same current range. The ratio of junction voltage to thermal voltage
  reaches 91.3. Both current-driven tests also compare SPICECraft against
  the inverse exponential current law within 10 nV.
- A diode with `IS=1e-14 N=1.5` has a 100 Ω resistor on each side.
  A supply sweep from 0 to 5 V in 0.5 V steps checks both terminal voltages.
  Their sum must equal the supply voltage within 10 nV, and the diode
  current must match the current in the lower resistor within 10 nA.

## Subcircuit parameters

Two [amplifier stages](spice-core/tests/ngspice_reference/subcircuit_parameters.rs)
share one parameterized definition with a local transistor model and a nested bias cell.
Six DC voltages must agree within 5 µV, and the output from 100 Hz to 100 kHz within 10 ppm.

## Grouped nodes

One [circuit](spice-core/tests/ngspice_reference/grouped_nodes.rs) writes the nodes of
R, L, V, I, E, G, D, M, J, S and X cards and of a definition with parentheses or commas.
Ten DC voltages must agree within 2 µV in both import modes. ngspice 44.2 does not find
the model after parentheses on D, Q and M cards, so the D and M cards use only commas.
It also connects `X1 (a,b c) cell` differently when a definition writes its ports as
`(a,b,c)`. SPICECraft connects them in order.

## DC recovery

SPICECraft needs its [recovery searches](ANALYSES.md#dc-recovery-searches)
to bias two circuits. The
[CMOS follower](spice-core/tests/common/cmos_follower.cir) has eight level 1
transistors and needs them at most inputs. The [macromodel](spice-core/tests/common/tl07x.cir)
follows the published TL07x structure with JFET inputs, diode clamps and gains
up to 5 million. Its polynomial sources are written as separate linear ones.

A [power MOSFET macromodel](spice-core/tests/common/power_mosfet.cir) contains a
clamp diode that carries about 1e−32 A. Its bias at four gate voltages must agree
within 0.1 µV. After a 10 V gate pulse, both crossings of the drain voltage must
agree within 0.1 ns. ngspice runs this pulse with `reltol=1e-6`, since it stops at the
first edge with the tolerance of the other tests.

The [tests](spice-core/tests/ngspice_reference/dc_recovery.rs) compare internal
nodes as well as the output.

## DC sensitivity

The divider has a 9 V supply, a 1.5 mA current sink and a 5 V output. A
second voltage source and an oppositely directed current source both have
zero bias. Their derivatives remain nonzero at 1/3 V/V and 666.67 V/A.
The test repeats with all sources at zero. It reads the named voltage,
current and resistor derivatives from ngspice's `.SENS` plot. The resistor
tolerance allows for the roughly 1 ppm difference between those derivatives
and the exact divider slopes in ngspice 44.2.

For a biased diode, ngspice 44.2 reports errors while querying geometry
parameters during `.SENS`. The test instead takes centered differences of
ngspice DC sweeps with steps of 10 µV, 10 nA and 0.01 Ω. These checks cover
the independent sources and series resistor only.

The [differential voltage and branch current tests](spice-core/tests/ngspice_reference/sens_outputs.rs)
use a 1 kΩ, 2 kΩ and 3 kΩ ladder between 9 V and 1 V. A 0.5 mA sink
loads the first tap. The middle section drops 2.5 V at 1.25 mA, with a
zero-volt sensor in series. The tests reverse the voltage probes, measure
ground relative to the second tap and reverse the floating sensor. Its
current changes sign when reversed, while its derivative with respect to
its own voltage remains −1/6000 S. Setting the sensor to 0.15 V in the
original direction reduces the current to 1.225 mA.

A second diode test uses a 0.8 V drive and a 0.1 V sense source. Centered
ngspice sweeps perturb each source by ±10 µV and the series resistor by
±0.01 Ω. The same solutions give the slopes of the voltage across the
diode and the current into the positive terminal of the sense source.

For nonzero output `y`, each test also compares normalized sensitivities
against `(p / y) × dy/dp` using the ngspice bias and slope. At zero output
this ratio is undefined. The test checks SPICECraft's convention of
reporting zero separately.

## Controlled sources

The same four sources run at the top level and inside two nested subcircuits.
Each output drives a 1 kΩ load connected to a 1 V reference. The F and H
sources sense current through a local voltage source declared later in the deck.
With a 2 V drive, its signed current is −2 mA. The resulting node voltages
relative to ground are 5 V, −3 V, 7 V and −7 V for E, G, F and H.

At 1 kHz the reference has a 0.5 V AC component and the drive has a 90°
phase shift. The tests check both components of the resulting voltages
and sense current. A piecewise linear drive then rises from 0 V to 3 V
and falls to −1 V. Four samples at 0.5 ms intervals through 2 ms check
both ramps, the peak and the current reversal.

The heavily loaded E source has a voltage gain of two. A 1 µΩ load makes
even a small output resistance measurable. A 1 µV DC input must produce
2 µV across the load. At 1 kHz the same input amplitude has a 45° phase
shift and the source supplies 2 A peak. The transient input changes from
2 µV to −1 µV between 1 µs and 2 µs.

The scalar behavioral voltage check uses a 2 µV offset and a 1 µΩ feed
resistor. The reference deck represents the SPICECraft model with an ideal
2 µV source in series with another 1 µΩ resistor. With zero DC feed, the
source delivers 1 A. The 2 µV AC feed at 45° instead sends 1 A into the
source. The test compares output voltage and all three signed current
components. It qualifies the series model only.

## Explicit temperature

Both simulators read the same `.TEMP` and analysis directives for each temperature.
The flat diode circuit uses a 5 V supply, a 1 kΩ resistor and a literal temperature.
The second circuit drives a diode inside a subcircuit with 1 mA and sets the
ambient temperature through `.TEMP {TC}`. Its model keeps `TNOM=20` throughout.

The resistor test uses `.NOISE V(out) I1 LIN 1 1k 1k`. SPICECraft must also
match the Johnson noise density `√(4 k T R)` within 1e−8 relative, using the
specified Celsius temperature plus 273.15 to obtain kelvin.

## Input-referred noise

The two-stage RC ladder tests call `NoiseAnalysis::run_sweep_with_input` at
27 °C and compare both densities with ngspice's `onoise_spectrum` and
`inoise_spectrum` at five frequencies, one per decade. A separate ngspice AC
sweep checks the real and imaginary parts of the transfer with a unit drive.

One test uses a voltage source in series with 1 kΩ. The other uses a current
sink in parallel with 1 kΩ. The two circuits have the same output noise, but the
sink reverses the transfer polarity. At 10 Hz the gains are about 0.5 V/V
and −500 V/A. Dividing the output noise by the transfer magnitude gives
approximately 9.97 nV/√Hz and 9.97 pA/√Hz at the respective inputs.

## Reverse diode breakdown

A 10 V source drives a 5.1 V diode through 1 kΩ with the anode grounded.
Both simulators read the same model cards, with strict parsing in SPICECraft.
At 27 °C with `IS=1e-14 IBV=1m`, ngspice 44.2 gives 5.140889 V at the cathode,
−4.859111 mA through the source and a gain of 0.00529479 V/V at 100 kHz.
The other decks exercise default `IBV` and `NBV` with `N=1.5`, a separate
`NBV=2`, and 10 Ω or 100 Ω in series with a junction that has `TT=1u`.
The 100 Ω cases compare both components of the gain at −40 and 100 °C
with `TNOM=35`.

## Diode charge storage

The AC test measures terminal admittance from the signed current through a
1 V source. Biases of −0.6, 0.17, 0.50 and 0.75 V exercise reverse bias and
both sides of the depletion boundary. The model has `CJO=10p VJ=.76 M=.38`,
`FC=.4` and `TT=12n`. Temperatures of −40, 50 and 125 °C bracket `TNOM=50`.
The colder decks also check the equivalent names `CJ0`, `CJ`, `PB` and `MJ`.
With 22 Ω of series resistance, the junction voltage differs from the
terminal voltage and the resistance changes both components of admittance.

The transient test drives a diode through 100 Ω. The supply rises to 1.5 V,
holds for 400 ns and falls to −1 V in 100 ns. The diode has 22 Ω of series
resistance and 500 pF of zero-bias depletion capacitance. At the end of the
falling ramp, the terminal voltage is below −50 mV with `TT=0`. With
`TT=100n`, stored diffusion charge keeps it above 250 mV.

## BJT depletion capacitance

At 27 °C the AC tests isolate one 10 pF junction at a time and disable
transit-time charge with `TF=0 TR=0`. A 1 V base drive at 1 MHz makes
`−Im(I(Vb)) / (2πf)` the incremental capacitance in farads. The tests use
forward-positive bias values of −0.6 V, 0 V, 0.1 V, the boundary `FC × VJ`
and 0.48 V. The PNP test reverses the base voltage.

| Junction | Potential VJ | Grading exponent M | FC | Boundary |
|---|---:|---:|---:|---:|
| ngspice defaults for either junction | 0.75 V | 0.33 | 0.5 | 0.375 V |
| NPN base-emitter override | 0.65 V | 0.45 | 0.4 | 0.26 V |
| PNP base-collector override | 0.85 V | 0.27 | 0.3 | 0.255 V |

Below the boundary the capacitance is `C0 × (1 − V/VJ)^(−M)`. Above it,
the capacitance follows the tangent at the boundary. Two transient ramps
exercise those overrides with a 1 kΩ resistor, 1 nF zero-bias capacitance
and negligible junction conduction. After the input settles at 0.45 V,
integrating `R C(V) / (0.45 − V)` between two forward biases must recover
their 2 µs separation within 1 ns.

## BJT transit times

Both polarities use `IS=2e-14 BF=5 BR=2` at 27 °C. The AC tests set
forward-positive base-emitter and base-collector voltages of 0.65 V and
0.60 V. A 1 V base drive at 1 MHz gives the junction capacitances from
`Im(I(VE)) / (2πf)` and `Im(I(VC)) / (2πf)`. Their sum must equal
`−Im(I(VB)) / (2πf)`.

Each transit time multiplies the slope of its transport current. With
`TF=2n TR=5n`, ngspice gives about 126.886 pF at the emitter and 45.900 pF
at the collector. The tests also omit either or both transit times to
check their zero defaults, then add 3 pF and 4 pF of constant depletion
capacitance. The 10 ppm tolerance allows for differences in thermal voltage
inside the exponential.

For the transient tests, a 1.2 V supply magnitude keeps one junction reverse
biased while the base drive falls from 200 µA to 50 µA in 10 ns. Swapping the
emitter and collector isolates the other junction. In both directions, the
gain times the transit time is 10 ns. With `x = t / 10 ns`, the conductive
base current follows `Ib + dIb/dx = Idrive`. The tests solve this equation
over the ramp and the following 30 ns plateau, then compare each simulator's
base voltage to the inverse exponential current law.

For the nonlinear charge derivatives, the [BJT distortion tests](spice-core/tests/integration_bjt_transit_distortion.rs)
use analytic harmonics. In a separate ngspice 44.2 check with the NPN above,
the emitter and base had zero DC bias, the collector was at −0.65 V and the
base received a 1 mV peak drive at 10 MHz. Changing `TR` from zero to 10 ns
changed the AC base current from 31.72 µA to 50.94 µA. The second and third
harmonics in `.DISTO` stayed unchanged, suggesting that this calculation
omits the nonlinear reverse transit charge.

## BJT Early effect

The DC tests connect a 1 kΩ load to the collector or emitter, hold the base
at 0.65 V and use a 4 V supply. For PNP devices the voltages change sign.
The tests omit both Early voltages, set both to zero, set either alone,
then set both to positive or negative values. The 25 µV allowance covers
the effect of thermal voltage on the load current.

At 10 MHz, three separate unit drives give the full complex terminal
admittance matrix. Each drive measures the current into all three voltage
sources. Both polarities use `TF=2n TR=5n` at four bias points, including
forward and reverse operation and two cases with both junctions conducting.
Driving the collector changes the forward charge at fixed base-emitter
voltage. The imaginary part of the emitter current isolates that coupling.

The transient test holds the base-emitter voltage at 0.65 V in the forward
direction and ramps the collector voltage magnitude from 1.2 V to 2.2 V
and back. Each ramp takes 10 ns. The base-collector junction stays reverse
biased. The resulting change in base current is
`TF × IF × (dVc/dt) / VAF`, where `IF` is the forward transport current.
A controlled source copies the current into a 1 kΩ resistor in parallel with
2 pF. Both simulators must match the analytic 2 ns response to the two
current pulses. Changing `VAF` from 35 V to −35 V reverses the response.

## BJT knee currents and base leakage

The [base charge tests](spice-core/tests/ngspice_reference/bjt_base_charge.rs)
use a common 2N3904 card without its terminal resistances and bias-dependent
transit time, and a second card with low knee currents in both directions.
ngspice places `GMIN` across each junction, while SPICECraft connects 1 pS
from each node to ground. The decks for ngspice therefore set
`gmin=1e-18`, and the current tolerances have a 5 pA floor.

At 27 °C and 5 V behind a 10 Ω load, 300 µA of base current gives a collector
current of 43.2 mA in both simulators. Without the knee and the leakage it
would be 130 mA. The relative tolerance on current allows for the difference
in thermal voltage, which appears inside each exponential.

The transient test drives the base from 10 µA to 400 µA and back with
`TF=2n` and a 3 mA knee, using 0.1 ns steps in both simulators.

## Level 1 JFETs

The common-source amplifiers use `BETA=200u`, `VTO=-2`, `LAMBDA=0.02` and
`IS=1e-14`. Both depletion-mode polarities use a negative pinch-off voltage.
The P-channel test reverses the DC supply and gate bias. Each test also
swaps the drain and source leads and repeats both operating points.

With a 1 kΩ load, supply magnitudes of 10 V and 0.5 V give output magnitudes
near 9.465 V and 0.325 V. An external 100 nF capacitor sets the phase shift.
The tests compare real and imaginary components of the output voltage and
`I(Vdd)` for a 1 V AC gate drive. They omit intrinsic capacitances and
series resistances.

A separate test grounds both ends of the channel and uses `IS=2e-12`.
The two gate junctions share 200 µA of forward bias. The test checks the
gate voltage near ±0.459 V and the incremental voltage for a 1 mA AC drive.

The [strong forward bias tests](spice-core/tests/ngspice_reference/jfet_forward.rs)
exercise gate voltages above 80 times `N × VT`, where `VT` is the thermal
voltage. Both channel ends are grounded. At −150 °C with `IS=1e-21 N=1.2`,
a 1 mA drive gives a gate voltage magnitude of 1.17355 V. A 100 µA
increment gives 1.27347 mV at 1 kHz. The PJF test reverses both drives
and both voltages. Sweeps starting at zero cover the same cold junctions
and a separate 27 °C case with `IS=1e-42`.

At −150 °C the transient test adds `CGS=40p CGD=20p` and ramps the gate
current magnitude from 0.2 to 4.2 mA and back. Stored charge keeps the
gate voltage about 4.51 mV above its initial magnitude at the end of the
ramp. With a ramp starting at zero current and the same capacitances,
ngspice 44.2 aborted at 5 ps with a minimum timestep error. The transient
comparison starts from the 0.2 mA operating point.

The noise tests repeat all eight amplifier configurations with `NLEV=2`.
Setting ngspice to 26.85 °C matches SPICECraft's default 300 K noise
temperature. Each test compares the channel and load resistor contributions
at the output with `onoise_j1_id` and `onoise_r1_thermal`, then checks the
total output and equivalent gate input noise. At 1 kHz the channel alone
contributes about 2.36 nV/√Hz in saturation and 0.749 nV/√Hz in the ohmic
region. These fixtures cover white thermal noise and omit flicker noise.

### JFET depletion capacitance and feedback

The ngspice level 1 defaults are `CGS=0 CGD=0 PB=1 FC=0.5`. With a nonzero
capacitance, each junction follows the square-root law
`C(V) = C0 / sqrt(1 − V/PB)` up to `FC × PB`, then continues along its
tangent. Forward bias is positive for either polarity. At 1 MHz a 1 V gate
drive and clamped drain and source voltages let the tests recover each
capacitance from the corresponding branch current's imaginary part.

The tests use `CGS=10p CGD=5p` with the default potential and boundary,
then `PB=0.8 FC=0.4`. They exercise `AREA=1.5` and `M=2` separately and
together. At 85 °C the clamped test sets `TNOM=40`. A second circuit drives
the gate through 4.7 kΩ and loads the drain with 1 kΩ. Its complex gate
and drain voltages measure feedback through the intrinsic capacitances.

The transient tests apply one half cycle of a 500 kHz sine to the drain.
At 27 °C a 10 GΩ gate return allows very little charge to escape. When the
drain reaches ±2 V, the gate reaches about ±0.468 V and crosses the 0.32 V
boundary. Integrating both capacitance laws at this bias must give a net gate
charge below 0.5 fC. At 85 °C a 100 kΩ return discharges the gate during the
pulse, leaving about 60 mV of opposite polarity when the drain returns to zero.

### JFET temperature

Each simulator reads the same `.TEMP` and model cards. A 5 V supply,
−1 V gate bias and 1 kΩ load set the N-channel operating point. The P-channel
circuit reverses the DC voltages. A 100 nF load makes both components of the
AC gain observable. All three models use `LAMBDA=0.02`.

| Model temperature parameters | Channel temperature law |
|---|---|
| Defaults | Constant `VTO` and `BETA` |
| `TNOM=40 N=1.3 EG=1 XTI=3 TCV=1m BEX=-1.5` | Linear threshold shift and power of the absolute temperature ratio |
| `TNOM=20 N=1.4 EG=1.02 XTI=1.7 VTOTC=-0.7m BETATCE=-0.35` | Linear threshold shift and exponential scaling of `BETA` |

Two more devices have grounded drains and sources. Their gates see 0.5 V of
forward bias and 0.2 V of reverse bias. For the default model at 85 °C,
the respective current magnitudes are about 226.55 µA and 20.76 pA.
In ngspice 44.2, omitting `XTI` gives the same gate-current scaling as
`XTI=0`, even though `showmod` displays 3. The test sets ngspice's junction
shunts to `1e-30` S and removes the current through SPICECraft's 1 pS node
shunts to isolate the much smaller reverse leakage at −40 °C.

## Level 1 MOSFETs

The NMOS and PMOS tests each use a 5 kΩ load and repeat the measurements
after swapping drain and source. At 0.5 V reverse body bias, the four DC
samples span the nominal model temperature of 20 °C. The wider tolerance at
100 °C accounts for different default substrate leakage. For compatibility
with earlier decks, SPICECraft defaults to `IS=0`. ngspice 44.2 defaults to
`IS=1e-14`.

At 27 °C, the tests sweep the reverse body bias from zero to 1 V. After
restoring the 0.5 V bias they apply a 1 V AC drive to the gate and then to
the body. Each run holds the other terminal at AC ground. The signed real gain at
1 Hz checks the two transconductances without relying on a capacitance model.

The lateral diffusion test uses three devices sharing a model with
`LD=.25u`. Each has a drawn length of 2.5 µm, an effective length
`Leff = L − 2 × LD` of 2 µm and a width of 16 µm. With `M=2.5`,
`β = M × KP × W / Leff` is 2 mA/V². The 1 kΩ loads give drain voltage
magnitudes of 0.5 V in the linear region and 1.5 V in saturation. A third
device with the default multiplier of one gives 2.1 V in saturation.
The corresponding gains are −0.5, −2 and −0.8 V/V for both polarities.

The overlap tests keep the channel in cutoff and omit `TOX`. A 1 V AC gate
drive with the other terminals held at AC ground isolates `M × CGSO × W`,
`M × CGDO × W` and `M × CGBO × Leff` in the source, drain and body currents.
The gate supply carries their negative sum. The tests check three geometries
for both polarities and reverse the DC drain and source biases on the second
geometry. The 16 µm wide device with `M=2.5` gives 40, 20 and 15 pF.

For the 20 µm wide, 2 µm long devices, ramping the drain by ±0.2 V in
100 ns gives an equivalent gate drive of `Cgd × dVd/dt = ±20 µA` for a
10 pF gate-drain overlap. The 10 kΩ gate resistor and 36 pF total gate
capacitance give a 360 ns time constant. Both simulators must reproduce
the exponential rise to ±48.507 mV and the subsequent decay toward zero.
Repeating the ramp on the 16 µm wide device with `M=2.5` gives a 750 ns
time constant and a peak of ±49.931 mV.

The [body current tests](spice-core/tests/ngspice_reference/mos_body.rs)
hold the channel in cutoff and measure the signed drain, source and
substrate currents. A 1 V AC substrate drive gives the corresponding
conductances. With `IS=1n JS=20 AD=100p AS=80p M=2.5`, the density times
each area and multiplier gives saturation currents of 5 and 4 nA. Omitting
or zeroing either area or `JS` selects `M × IS` on both junctions, giving
2.5 nA each.

Both polarities run at the nominal 35 °C and at −40, 27 and 100 °C.
The tests set ngspice's junction shunts to `1e-30` S and remove the current
drawn by SPICECraft's 1 pS node shunts. ngspice 44.2 drops the exponential
term at a reverse bias of three thermal voltages. This causes a jump of
about 5% of the saturation current. SPICECraft evaluates the smooth
Shockley law throughout. The reverse-bias comparisons use 25 mV, where
both models retain the exponential, and 1.8 to 2 V, where it is negligible.

A current-driven test grounds both diffusions, putting the two junctions
in parallel. With `JS=.05` their combined nominal saturation current is
22.5 pA. At 35 °C a 1 mA bias gives a substrate voltage magnitude of
0.467615 V. A 1 µA AC drive produces about 26.55 µV at 1 kHz.

The body junction tests drive the substrate at 1 MHz with the gate
grounded and the drain and source held at fixed voltages. Comparing
quadrature currents isolates depletion capacitance from the conductive
substrate currents in ngspice. At zero bias and the nominal 35 °C,
`CBD=9p CBS=4p` and `M=2.5` give 22.5 and 10 pF. Five bias pairs at each
temperature cover both channel orientations in cutoff and take each
junction past the forward continuation point `FC × PB`. The model uses
`MJ=.37 FC=.25 PB=.8`.

Repeating these tests with `CJ=.1 CJSW=100n MJSW=.75` checks the
temperature and bias dependence of the bottom and sidewall capacitances
separately. At zero bias, `AD=100p AS=80p` give 10 and 8 pF from area.
The perimeters `PD=50u PS=30u` add 5 and 3 pF. The instance multiplier
of 2.5 brings the totals to 37.5 and 27.5 pF. Explicit `CBD` and `CBS`
values, including zero, replace only the corresponding area contribution.
With the default `PB=.8`, a reverse bias of 0.8 V divides both contributions
by √2. Setting `MJ=0` leaves the sidewall grading at its default `MJSW=.5`.

For the transient check, `UIC` starts the drain and source at zero charge.
Separate current ramps charge and partially discharge the reverse-biased
junctions with the gate and body grounded. With `MJ=.5`, integration gives
`|V| = x + x²/(4 × PB)`, where `x` is the absolute injected charge divided by
the effective zero-bias capacitance. Both simulators must match this law
at seven times per junction for NMOS and PMOS.

A second transient circuit splits the same zero-bias capacitance equally
between a constant area term and a graded sidewall with `MJSW=.5`. Adding
the two charges gives `|V| = PB × ((sqrt(4 + 2x/PB) − 1)² − 1)`. Both
circuits use the same current ramps, so their voltage difference tests
the effect of grading.

## Poles, zeros and harmonic distortion

Each complex pole matches one ngspice root, regardless of order. The tests
using a named voltage source measure `v(out)` relative to ground. The RLC
low-pass filter has a conjugate pair near −5000 ± j8660 rad/s. The RC ladder
adds a finite zero near −1000 rad/s.

Four more tests ask both simulators to read `.PZ` from the same netlist.
With an existing voltage source, `.PZ in 0 out 0 VOL PZ` gives the expected
−1000 rad/s pole for a 1 kΩ resistor and 1 µF capacitor. Replacing the source
with a 1 kΩ shunt leaves the voltage transfer unchanged. Switching to `CUR`
makes the capacitor discharge through both resistors, giving −500 rad/s.
The current test uses a port free of ideal voltage sources.

The differential test uses `.PZ inp inn op on VOL PZ` with unequal RC loads
on the two output nodes. Its poles are near −1408.25 and −591.75 rad/s,
and its finite zero is near −666.67 rad/s.

The diode circuit has a 0.9 V supply, a 1 kΩ series resistor and a 10 nF
capacitor across the junction. The operating point determines both its pole
and its weak-signal response. The 100 ppm tolerance allows for the sensitivity
of the junction derivatives to microvolt-scale changes in DC bias.

The programmatic test uses a 1 mV peak AC source. The ngspice deck adds
`DISTOF1 1m` to set the distortion drive. The tests compare
second and third harmonic peak voltages with `disto1` and `disto2`, respectively.
The reference distortion percentage is `100 × hypot(H2, H3) / H1`, with
the fundamental amplitude H1 taken from the separate ngspice AC solve.

Three diode tests give both simulators the same source cards, `.DISTO`
directive and `.PRINT DISTO V(out)` selection. They compare the fundamental
frequencies and the magnitudes of the two complex ngspice harmonics.

- `DEC 1 100 10k` uses `AC 8m 20 DISTOF1 1m 45` to check that the 1 mV
  distortion drive is independent of the AC drive.
- `LIN 1 100 300` uses a 1 µA peak current source. For this analysis,
  ngspice 44.2 counts interior points, giving 100, 200 and 300 Hz.
- `OCT 1 100 750` stops at 400 Hz. Two series voltage sources at 45° and
  −45° test the effect of relative phase on their combined peak amplitude.

In ngspice 44.2, a current source's `DISTOF1` drive gave the opposite sign
to its AC drive in the diode fixture. The single current drive has the same
harmonic magnitudes under either convention. These tests exclude mixed
voltage and current drives where the sign can change the combined amplitude.

The JFET distortion test applies a 1 mV peak gate drive at 100 Hz, 1 kHz
and 10 kHz. It covers the N-channel amplifier in saturation and the P-channel
amplifier in the ohmic region with drain and source reversed.

## Transient decks with their own references

The [transient decks](scripts/decks/transient) hold the limits for the control of the time
step ([#38](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/38)). The limits were fixed
before the control is written. `scripts/check.sh` runs these decks with default settings:

```sh
python3 scripts/deck_check.py --binary target/debug/spicecraft --transient
```

The error is the largest distance between the [reference](scripts/transient_references.py) and
the straight lines through the printed samples. No reference comes from SPICECraft. Most are
closed forms. For decks E, F, L and R a small program solves the equations, with an error below
0.4, 0.3, 1 and 0.7 mV.

`scripts/check.sh --reference` compares each reference with ngspice at a very small largest
step. The difference must stay below a tenth of the limit. For deck L this covers the first
1.3 µs of 20 µs and for deck N the first 1 µs of 100 µs. After that these circuits are at rest.
The remaining difference has these causes:

- Between samples ngspice has straight lines too. This is the main part for pulses and for the
  inverters.
- With `UIC`, ngspice prints its first sample after time zero. This is 0.25 mV in deck O.
- ngspice opens and closes a switch at the first step after the threshold. This moves the mean
  of deck K by about 0.5 mV, and decks F and R by less than 1 mV.

No deck meets all its limits today: 7 have too large an error and 14 need too many steps. The
second deck G and deck H have both faults. The values below come from runs without a step limit.

In the check, a run stops at the step limit of its deck. Such a deck has a `STOPS` note. The
check then compares only the part before the stop, for deck C the first 15 µs of 10 ms, and the
run must reach a least time. It does not check the limits for the whole run. A deck that ends
with too large an error has a `KNOWN` note with the present range. All notes name
[#155](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/155). When a run ends within its
step limit, or an error comes within its limit, the check fails until the note is removed.

For deck P the voltage must also swing as often as the reference and reach half of its largest
value. This finds missing cycles and strong damping. The design has no limit for weak damping or for
an amplitude that grows. The check of deck B also has a limit for the period, 0.4 µs. Today the
period is 17 µs too long, and a second `KNOWN` note records this. Until the note goes, lost
cycles or damping at the end of deck B can pass.

| Deck | Largest error | Today | Most steps | Today |
|---|---|---|---|---|
| A: step beside a 400 V rail | 5 mV | **39 mV** | 900 | 91 |
| B: 1 mV tank | 0.3 mV | **1.9 mV** | 2,000 | 161 |
| C: sine into an RC filter | 10 mV | 0.01 mV | 1,500 | **228,366** |
| D: pulse into an RC filter | 5 mV | 0.3 mV | 3,000 | **268,796** |
| E: inverter with a load | 20 mV | 0.3 mV | 4,000 | **95,851** |
| F: buck converter | 20 mV | 0.5 mV | 50,000 | **127,835** |
| G: load step after 10 V, from 5 ms | 0.2 mV | **12 mV** | 2,500 | 556 |
| G: load step after 400 V, from 5 ms | 0.2 mV | **32 mV** | 2,500 | **9,878** |
| H: 10 mV after a 400 V pulse, from 490 µs | 0.1 mV | **0.11 mV** | 3,000 | **134,751** |
| I: inverter without storage | 5 mV | 0.03 mV | 1,500 | **5,846** |
| I: time at 2.5 V | 341.42 ± 0.1 µs | 1 ns away | | |
| J: inverter behind an RC filter | 15 mV | 0.4 mV | 1,500 | **4,380** |
| J: time at 2.5 V | 83.53 ± 0.1 µs | 7 ns away | | |
| K: PWM switch, mean voltage | 2.502 V ± 10 mV | 0.9 mV away | 5,000 | **61,277** |
| L: diode recovery | 50 mV | **6.8 V** | 1,500 | 270 |
| M: junction of 1 fF | 10 mV | 0.03 mV | 600 | **7,668** |
| N: 205 MHz RLC circuit | 0.1 V | **4.4 V** | 6,000 | 678 |
| O: RC discharge | 5 mV | 0.003 mV | 300 | **4,922** |
| P: 100 cycles of a tank, period | 198.69 µs ± 0.1 % | 0.001 % away | 10,000 | **273,863** |
| Q: 1,000 pulses | 1 mV | 0.003 mV | 45,000 | **826,812** |
| R: boost converter | 30 mV | 0.9 mV | 50,000 | **106,992** |

## Transient comparisons

The RC and RL tests run the same `.TRAN 10u 2m 0 1u` deck in each simulator,
with and without `UIC`. The 1 kΩ resistors give both the 1 µF capacitor and the
1 H inductor a time constant of 1 ms. At 0.1, 0.5, 1 and 2 ms, each output
must also match `Vdrive + (Vstart − Vdrive) × exp(−t / 1 ms)` within 5 µV.

- Ordinary startup uses the equilibrium voltage even when the elements specify
  `IC=`. With `UIC`, omitted initial conditions default to zero.
- The explicit initial conditions set the capacitor voltage and the inductor
  current. A current of 1 mA into the load gives 1 V. Reversing both elements
  reverses both output signs during zero-input decay.
- Two sources combine `DC 4` with a waveform delayed by 3 ms. The pulse starts
  at 1 V and the zero-phase sine starts at 2 V. These levels set the initial
  bias and remain constant throughout the 2 ms run.

The `.IC` tests compare the voltages at both terminals of a 1 µF capacitor.
Two 500 Ω resistors connect its terminals to 4 V and
ground. The operating point stays at 4 V and 0 V. Ordinary `.TRAN` pins the
nodes at 2 V and −1 V at time zero. When released, they move to 3.5 V and
0.5 V, preserving the 3 V difference, then relax with a 1 ms time constant.
With `UIC`, ngspice begins at the first positive step, so the comparisons
start at 10 µs.

A second circuit holds the reference terminal at 1 V and specifies only
`.IC V(out)=2`. Ordinary startup pins the output at 2 V. With `UIC`, the
unlisted reference contributes zero to the initial capacitor voltage, so
the 1 V reference lifts the output to 3 V. Reversing the capacitor and
specifying `IC=.5` overrides the node assignment and starts the output at
0.5 V with `UIC`.

For a diode with series resistance, `.IC V(out)=-.3` and `UIC` set the
junction to −0.3 V. A 1 mA source drops 0.5 V across the 500 Ω resistance.
The external terminal therefore starts at 0.2 V and rises by 1 mV per µs as
the constant 1 µF junction capacitance charges.

The delayed sine test uses `DC 4 SIN(2 3 1k 100u 1k 30)`. The transient
voltage holds at 3.5 V until oscillation and damping begin at 100 µs. The
test compares samples at 99 and 101 µs and checks the exact delay against
the formula to avoid interpolating across the change in slope. A subsequent
operating point still gives 4 V.

The single RC and RL tests request an initial step equal to the 1 µs
time constant. A 1 V source charges the load through 1 kΩ. Separate tests
discharge a 1 nF capacitor or 1 mH inductor using reversed initial conditions.
At 1, 2, 5 and 10 µs, the output must agree with both the analytic exponential
and an ngspice run with a 1 ns maximum step.

The coupled winding startup check uses a 1 V drive through 1 kΩ,
two 1 mH inductors and `K=±0.99`. With a 1 kΩ secondary load the
time constants are 1.99 µs and 10 ns. At 20 ns the secondary voltage
is about ±0.4273324 V and its winding current has the opposite sign.
Shorting that winding with a zero-volt sensor leaves an effective
primary inductance of 19.9 µH. At 40 ns the primary voltage is
0.13398194 V. SPICECraft starts with the entire interval available.
ngspice uses at most 2 ps per step. Both read the exact final sample
to keep interpolation out of the comparisons.

The [underdamped RLC test](spice-core/tests/coupled_startup.rs) drives a
200 Ω resistor, 1 mH inductor and 1 nF capacitor in series with 1 V.
SPICECraft requests an initial 1 µs step with `UIC`. The ngspice reference
uses `tran 1n 12u 0 0.2n UIC`. Both runs read the last accepted sample at
12 µs directly. The capacitor voltage is about 0.774 V and the signed
inductor current has reversed to about −177.49 µA. The 1 kΩ characteristic
impedance relates the 3 µV and 3 nA tolerances.

The damped sine tests use a 1 kHz carrier with a 90° phase and a damping rate
of 10⁶ s⁻¹. A 1 mA source charges a 1 nF capacitor from zero with `UIC`.
A second circuit applies a 1 V source to a 1 kΩ, 1 nF low-pass filter after
a 10 µs delay. SPICECraft starts with a requested 10 µs interval. The
ngspice maximum step is 1 ns. The tests compare the output 1, 2, 5 and
10 µs after the decay begins.

The zero-charge startup tests use `.TRAN 10n 3u 0 1n` at 27 °C and sample
each voltage seven times from 50 ns through 3 µs. Ordinary startup keeps each
device at equilibrium. With `UIC`, each active junction starts with zero
charge. Both simulators must also match these analytic responses within 2 µV.

- A 1 mA source drives a diode with `TT=1u RS=100 IS=1u`. The series
  resistance drops 100 mV throughout. The current in the Shockley equation
  grows as `1 mA × (1 − exp(−t / TT))` as the diffusion charge builds.
- A −100 mV source drives the NPN base or NJF gate through 100 kΩ. A separate
  2 V source biases the collector or drain. The constant 10 pF base-emitter
  capacitance gives a 1 µs exponential. The gate-source capacitance follows
  `10 pF / sqrt(1 − Vgs / 0.8 V)`. The test integrates this law analytically.

Two more `UIC` tests apply a 0.4 V step to one terminal and check how
charge redistributes at another. The shared node starts with zero net
charge. The two capacitors can each acquire a nonzero voltage immediately.
Reversing the device polarity and drive reverses the results.

- A MOS1 drain has 10 pF to the body and 10 pF to the gate. The gate step
  brings the drain to 0.2 V. With a 1 µA drive and a 1 MΩ return, the
  drain follows `1 − 0.8 × exp(−t / 20 µs)` volts, reaching 0.276130 V at 2 µs.
- The JFET gate and BJT base each have two 10 pF junctions with a grading
  coefficient of 0.5 and potential of 0.8 V. Balancing their charges at
  the drain or collector step gives 0.1875 V. A 1 µA sink removes 2 pC
  over 2 µs, leaving the gate or base at 0.085802 V.

SPICECraft's time-zero voltages must match the charge balance within 1 nV.
Both simulators are checked against the analytical traces from 1 ns to
2 µs. For these two tests ngspice uses `reltol=1e-4` to avoid a minimum
timestep failure at the initial voltage step and `gmin=1e-18` to limit
artificial junction leakage.

A separate [MOS1 startup test](spice-core/tests/integration_uic_charge_sharing.rs)
documents a difference when a discrete capacitor has an explicit initial
voltage. With `.IC V(d)=.1` and `Cfix d 0 3p IC=.05`, SPICECraft constrains
the drain to 0.05 V at startup. ngspice 44.2 shares charge across all
three capacitances. Its initial drain voltage is approximately 0.267391 V,
given by `(20 pF × 0.3 V + 3 pF × 0.05 V) / 23 pF`.

The other adaptive transient tests start with 1 ns steps for the BJT ramps, JFET
sine drives and clipper, 50 ns for the RC pulse and 100 ns for the coupled windings.
SPICECraft chooses subsequent steps. Each test starts
from zero and compares linearly interpolated values at the same physical times.
For a finer reference grid, ngspice's maximum internal step is one tenth of the
initial SPICECraft step. The tolerances allow for both integration and interpolation.

Each circuit also has a check independent of ngspice.

- The constant-capacitance BJT tests apply a 100 mV ramp over 100 ns.
  Each base sees 100 kΩ and
  a total junction capacitance of 10 pF, giving a 1 µs time constant. Setting
  `MJE=0 MJC=0 TF=0 TR=0` keeps the ngspice capacitances constant and
  disables transit-time charge. The two NPN tests isolate the low-pass
  response through `CJE` and the collector-to-base coupling through `CJC`.
  The PNP test splits the capacitance into 6 pF and 4 pF. The base follows
  40% of the collector's high-pass response. All 18 samples must also match
  the ideal RC ramp solution within 2 µV.
- The pulse test checks the ramp response before appreciable diode current and
  the exponential tail over two RC time constants. Both diode circuits check
  the settled clamp voltage against the inverse Shockley equation within 2 µV.
- The clipper's 100 pF capacitance sees 100 Ω with the diodes off and roughly
  0.28 Ω during strong conduction. Reversing the ramp must reverse the output
  at equal time offsets, even across this change in time scale.
- With coupling coefficient 0.6, the inductance modes are 1.6 mH and 0.4 mH.
  For a 1 V step the secondary voltage in volts is
  `0.5 × (exp(−t / 160 µs) − exp(−t / 40 µs))`. All six samples must also
  match this response within 5 µV.

These thresholds apply to the specified fixtures. A passing run only checks the
quantities and operating points in the table.
