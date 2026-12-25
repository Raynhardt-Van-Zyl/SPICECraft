# Decks from other people

These 20 circuits show how SPICECraft treats decks that nobody of this project wrote or tuned.
[`external_check.py`](scripts/external_check.py) gives each one to SPICECraft and compares the
results with ngspice 44.2. In both modes 7 of the 20 circuits agree and 1 stops during the run.
Strict mode refuses the other 12. The default mode refuses 11 and runs `class_ab` without 10 fields
of its models, with warnings and wrong results. The aim is an honest picture, so decks that fail
stay in the set.

## The decks

| Kind | Deck | Circuit | Author | License |
|---|---|---|---|---|
| Amplifier | [rca3040](scripts/external/rca3040) | RCA 3040 wideband amplifier, 11 bipolar transistors | [University of California, Berkeley](https://ptolemy.berkeley.edu/projects/embedded/pubs/downloads/spice/spice3f5.tar.gz) | Berkeley |
| Amplifier | [mosamp2](scripts/external/mosamp2) | NMOS operational amplifier with 27 level 2 transistors as a follower | [University of California, Berkeley](https://ptolemy.berkeley.edu/projects/embedded/pubs/downloads/spice/spice3f5.tar.gz) | Berkeley |
| Amplifier | [class_ab](scripts/external/class_ab) | Class AB audio stage with driver, two bias diodes and an 8 ohm load | [Leonardo Araujo dos Santos](https://github.com/leonardoaraujosantos/learning_ngspice/blob/83590b91e0fc9922b74099d50218076960d8da60/circuits/04_amplificadores/classe_ab_push_pull.cir) | MIT |
| Amplifier | [inverting_amp](scripts/external/inverting_amp) | Inverting operational amplifier with a gain of 10 | [Yuval Levental](https://github.com/ylevental/eda-portfolio/blob/a5642e03fba9554d089cd59820a2d6307c9c458e/qucs-s-opamp-amplifier/inverting_amp.cir) | MIT |
| Filter | [sallen_key](scripts/external/sallen_key) | Sallen-Key low-pass filter of second order, 1 kHz | [X3lyz3](https://github.com/X3lyz3/embedded-engineering-handbook/blob/7bd671cd9ae91941816acd73b04cc6f54488f39e/simulations/sallen_key_lpf_1khz.cir) | CC0-1.0 |
| Filter | [butterworth](scripts/external/butterworth) | LC ladder low-pass filter of fourth order, 1 kHz | [Liguha](https://github.com/Liguha/Python-WDF/blob/26888a945f810f1e39d8faa52b13ca8f79550164/benchmark/simulation/spice_circuits/butterworth_lowpass_4.cir) | MIT |
| Filter | [twin_t](scripts/external/twin_t) | Twin-T notch filter, 1 kHz | [Liguha](https://github.com/Liguha/Python-WDF/blob/26888a945f810f1e39d8faa52b13ca8f79550164/benchmark/simulation/spice_circuits/twin_t_notch.cir) | MIT |
| Filter | [kick_drum](scripts/external/kick_drum) | Bridged-T filter that rings after a step, as in a drum machine | [Harnesser](https://github.com/Harnesser/tiny-spice-rs/blob/50e98fd7da028ec8525b476721211a7566725cfc/ngspice/drum-machine/kick_drum.spi) | Unlicense |
| Power | [buck_load_step](scripts/external/buck_load_step) | Buck converter, 28 V to 5 V, with a load step from 0.3 A to 3 A | [Lakshan Divakar](https://github.com/Lakshan-D/spacecraft-buck-converter/blob/f5ffd2f332e02cdea1c761027ab57454b35eaa59/spice/buck_load_step.cir) | MIT |
| Power | [flyback](scripts/external/flyback) | Flyback converter from 24 V with coupled inductors | [Luiz Carlos Gili and Pulsim contributors](https://github.com/lgili/Pulsim/blob/e292ab0cc8460c5c8c651b5f77416ffc38fb8f8a/benchmarks/spice/ngspice/flyback_converter.cir) | MIT |
| Power | [half_wave_rectifier](scripts/external/half_wave_rectifier) | Half-wave rectifier with a resistive load, 100 V and 50 Hz | [Gobal Krishnan V](https://github.com/engineer-e/Design-and-Simulation-of-Power-Conversion/blob/42f93ff1a3c23fe51170aa3a6503db09fa375a1c/half_wave_rectifier/code_arrangement_form1/half_wave_rectifier.cir) | BSD-3-Clause |
| Power | [triac_dimmer](scripts/external/triac_dimmer) | Phase dimmer for 120 V mains with DIAC and TRIAC models | [Maickol A. Fernández Obando, Vladimir Morera González, Jordi Pérez Barquero and Pablo José Navarro Robles](https://github.com/IPrometheusI/Dimmer/blob/632ddb3c891562cc9963710fd258427f289bf9cb/Simulaciones/ngspice/dimmer_original.cir) | CC-BY-4.0 |
| Sensor | [thermistor_transmitter](scripts/external/thermistor_transmitter) | 4-20 mA transmitter for a thermistor with regulator, amplifiers and 5 bipolar transistors | [Control System Integrators LLC](https://github.com/ControlSystemIntegrators/Therm_temp_4_20_xmtr/blob/56893f00feb0b1ebdfe9aa8de1cef05631a4554e/sim/device_level.cir) | MIT |
| Sensor | [photodiode_pixel](scripts/external/photodiode_pixel) | Pixel of a camera with photodiode, reset switch and JFET follower | [Tom Sander](https://github.com/TechnicToms/pushbroom-camera/blob/33abc1c7217784512ae9313abe325ee110c341d6/sim/pixel_3t.cir) | MIT |
| Sensor | [thermocouple_frontend](scripts/external/thermocouple_frontend) | Amplifiers for a thermocouple and a photodiode with operational amplifier macromodels | [Roshan Wang](https://github.com/spinnyballs/Tessera/blob/1763a0ddaa767d17f27d55a7cc008a9c7c3e718b/docs/designs/dual-fan-demo/dual_fan_frontend_ac.cir) | CC-BY-4.0 |
| Sensor | [pt1000_settling](scripts/external/pt1000_settling) | Input filter of a PT1000 probe that settles after the bias is on | [Resident-X](https://github.com/Resident-X/brew-state/blob/1738096312f54a256c1a6989ad78493b1e614ee5/hardware/sunbeam-em7000/main-board/circuit-proof/E_pt_settling.cir) | MIT |
| Oscillator | [colpitts](scripts/external/colpitts) | Colpitts oscillator with one bipolar transistor, about 1 MHz | [Leonardo Araujo dos Santos](https://github.com/leonardoaraujosantos/learning_ngspice/blob/83590b91e0fc9922b74099d50218076960d8da60/circuits/03_osciladores/colpitts_bc548.cir) | MIT |
| Oscillator | [timer_555](scripts/external/timer_555) | Astable 555 timer with a behavioral model and an LED, 1.4 Hz | [Yuval Levental](https://github.com/ylevental/eda-portfolio/blob/a5642e03fba9554d089cd59820a2d6307c9c458e/librepcb-555-timer/555_astable.cir) | MIT |
| Oscillator | [relaxation_oscillator](scripts/external/relaxation_oscillator) | Relaxation oscillator with one comparator for a class D amplifier | [MaxonXOXO](https://github.com/MaxonXOXO/Class-D-amp/blob/690c616b762abb8b3059d5b50335576425520327/simulations/stage9_relaxation_osc.cir) | MIT |
| Oscillator | [plasma_relaxation](scripts/external/plasma_relaxation) | Relaxation oscillator with a resistance that falls when the voltage breaks down | [Alex Lindsay and Carly Anderson](https://github.com/lindsayad/ngspiceInputFiles/blob/56f259a0674438549905fc8d79c118add4ce69eb/myRC.cir) | CC0-1.0 |

Each folder holds the original files and the license of their source. The two decks under CC BY
also have a `NOTICE` with the authors.
[`decks.json`](scripts/external/decks.json) records the address with the commit, the retrieval
date, the author, the license and the SHA-256 of each file. No file was changed. Two license
files were not copied from the folder of the deck: the Berkeley notice comes from the
[download page](https://ptolemy.berkeley.edu/projects/embedded/pubs/downloads/spice/index.htm)
of Spice3, and Tessera names CC BY 4.0 for its `docs` folder without the text of the license.

### How they were chosen

The 20 decks were chosen by kind of circuit, four of each kind, before SPICECraft ran on any of
them. The person who chose knew the list of supported features, but did not use it: no deck was
taken or left because of a feature. The candidates came from searches of public repositories.
A deck had to

- have a license that permits copies in this MIT repository, read at the source
- be a complete circuit in the author's own text, without a model from a manufacturer
- run in ngspice 44.2 without a change of the circuit.

At most two decks come from one source. Most are small and from 2025 or 2026. So the set says more
about decks that people write today than about large industrial circuits.

The model cards have round values and no notice of a manufacturer. In `thermistor_transmitter`,
some values of the `QN3904` and `QP3906` cards are close to rounded values of common 2N3904 and
2N3906 cards.

`relaxation_oscillator` is written for LTspice. ngspice reads its `if()` function only with the
setting `ngbehavior=ltpsa`, which the script gives for this deck.
`plasma_relaxation` belongs to the oscillators by its circuit, but with the values in the file
it settles at 7 V in ngspice.

## The limits

The limits were written on 2026-12-25 02:08 UTC, before the first run of SPICECraft on these decks.
A result agrees if every measurement of the deck is within its limit.

| Measurement | Allowed difference from ngspice | Reason |
|---|---|---|
| Bias and DC sweep | 0.1% of the value plus 100 µV | `RELTOL` is 0.001 by default in both programs |
| AC gain | 0.5% of the value plus 1e−6 of the largest gain of the signal | 0.1 mV of bias changes a transconductance by 0.4%. The second part is for deep notches |
| AC phase | 0.3° | 0.5% of a complex value is 0.29° |
| Transient value, mean, RMS, maximum and minimum | 1% of the largest voltage of the signal | Several times `RELTOL`, because errors of time steps add up |
| Peak-to-peak value | 2% of itself | Two extreme values, each with 1% |
| Time of an event | 1% of the time since the start of the window | A crossing moves with the error of the voltage |
| Frequency of an oscillator | 0.5% | The trapezoidal rule makes a period 0.13% too long with 50 steps in a period |

SPICECraft runs with the analysis card of the deck and its default settings. The ngspice value
comes from a finer run: `RELTOL=1e-5`, `ABSTOL=1e-14`, `VNTOL=1e-8`, `CHGTOL=1e-16`, and a
transient step that is at most as long as in the deck. Half of that step changes no value by more
than 1% of its limit, except in `buck_load_step` (1.2%), `relaxation_oscillator` (3%) and
`triac_dimmer` (21%).

With its default settings, ngspice itself misses the limits in two decks. In `colpitts` the step
of the deck allows only 10 points in a period: ngspice gives 1.26 MHz, and 1.09 MHz with fine
steps. In `rca3040` it gives a swing of 2.98 V instead of 3.25 V.

## The results

Two things are counted separately. "File" is the unchanged file of the author: does SPICECraft
read it? "Circuit" is the circuit alone. For it the script removes the title, `.control` blocks
and the cards for options and output, inserts the included files of the deck, and runs each
analysis of the deck or of its `.control` block alone.

A deck is "refused" if SPICECraft names something that it does not support, and it "fails" if the
solver stops or the time steps run out. This rule was corrected after the first results, in commit
`92f1505`. Before, the missing line in the message about `.control` made a file count as read. The
correction changed the files read from 9 and 1 to 3 and 2, and no count of the circuits.

| | Default mode | Strict mode |
|---|---:|---:|
| File read as written | 3 | 2 |
| Circuit imported | 9 | 8 |
| Circuit ran to the end | 8 | 7 |
| Circuit agrees with ngspice | 7 | 7 |
| Circuit differs from ngspice | 1 | 0 |
| Circuit stopped during the run | 1 | 1 |
| Circuit refused | 11 | 12 |

| Deck | File, default | File, strict | Circuit, default | Circuit, strict | Cause |
|---|---|---|---|---|---|
| rca3040 | refused | refused | refused | refused | `RB` and `CCS` of the bipolar model. `va 50` without `=` |
| mosamp2 | refused | refused | refused | refused | MOSFET `LEVEL=2` |
| class_ab | refused | refused | differs | refused | `RB`, `RC`, `RE`, `NF` and `NR` of the bipolar models. The default mode ignores them with a warning, and 9 measurements are 4 to 21 times their limit off |
| inverting_amp | refused | refused | agrees | agrees |  |
| sallen_key | read | refused | agrees | agrees |  |
| butterworth | refused | refused | agrees | agrees |  |
| twin_t | refused | refused | agrees | agrees |  |
| kick_drum | refused | refused | agrees | agrees |  |
| buck_load_step | read | read | agrees | agrees | Needs `--tran-max-steps`, which the script gives |
| flyback | read | read | fails | fails | The run stops at 28 µs with `Convergence failed`, see [below](#a-wrong-result) |
| half_wave_rectifier | refused | refused | agrees | agrees |  |
| triac_dimmer | refused | refused | refused | refused | `?:`, `&&` and `\|\|` in B sources |
| thermistor_transmitter | refused | refused | refused | refused | `max()` in B sources, `RB` and `RC`, a resistor with `r='...'`, `VALUE=` on a `G` card |
| photodiode_pixel | refused | refused | refused | refused | `RD` and `RS` of the JFET model |
| thermocouple_frontend | refused | refused | refused | refused | `min()` and `max()` in B sources |
| pt1000_settling | refused | refused | refused | refused | `abs()` in a B source |
| colpitts | refused | refused | refused | refused | `RB`, `RC` and `RE`. A capacitor directly at a 10 V supply in a `UIC` run |
| timer_555 | refused | refused | refused | refused | `?:` in B sources |
| relaxation_oscillator | refused | refused | refused | refused | `if()` in B sources. A print step of zero in `.TRAN` |
| plasma_relaxation | refused | refused | refused | refused | A resistance that depends on a voltage. `.IC` of 0 V at an 8 V supply |

Five of the seven circuits that agree come from files that both modes refuse. The default mode
refuses them only because of their `.control` block.

### Do the messages name the cause?

All refusals of the 12 circuits name the line and the element or the model, and most name the
unsupported field. These messages could be better:

- `Convergence failed` in `flyback` gives the time, but no element or node.
- `invalid behavioral source expression` in `triac_dimmer`, `timer_555` and
  `relaxation_oscillator` quotes the expression, but does not say that `?:` or `if()` is the
  unsupported part.
- The message about `.control` in the default mode has no line. The warning before it has one.
- In the default mode, `triac_dimmer` and `photodiode_pixel` stop with a missing subcircuit and a
  missing model. The cause is the ignored `.include`, which only a warning names.

### A wrong result

`flyback` led to this short deck. If `.TRAN` has a maximum step, the first step after the switch
opens is about 0.5 ns, several times the time constant of 0.1 ns, and the winding currents after it
are wrong. The diode must block then, so `V(out)` must stay at 1.540 V. SPICECraft gives 4.606 V at
20 µs in both modes and without a message. ngspice gives 1.540 V with the same maximum step and
with 1 ns. Without a maximum step SPICECraft gives 1.545 V.

The fault came with [#204](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/204) in v0.0.3.
v0.0.2 stops when the switch opens, with `Convergence failed`.

```spice
* The secondary current must stop when the switch opens.
V1 in 0 24
Vg g 0 PULSE(10 0 8u 1n 1n 1 2)
L1 in d 100u
L2 s 0 100u
K1 L1 L2 0.95
S1 d 0 g 0 SW1
D1 s out D1
C1 out 0 47u
.model SW1 SW(VT=5 VH=0.1 RON=5m ROFF=1Meg)
.model D1 D(IS=1m N=2 RS=5m)
.tran 0.5u 20u 0 100n uic
```

With a maximum step of 20 ns, the original deck gives 18.70 V at 2 ms instead of about 14 V.

## Missing features and the roadmap

"Only obstacle" counts the circuits that strict mode would import with this feature alone.

| Missing feature | Decks | Only obstacle | Version |
|---|---:|---:|---|
| Nonlinear expressions, 6 circuits in B sources and 1 in a resistor | 7 | 4 | [v0.6](ROADMAP.md#v06--op-amp-and-regulator-macromodels) |
| `RB`, `RC`, `RE` of bipolar transistors | 4 | 0 | [v0.3](ROADMAP.md#v03--small-signal-vendor-models) |
| `NF`, `NR` or `CCS` of bipolar transistors | 2 | | not in the plan |
| `RD`, `RS` of JFETs | 1 | 1 | [v0.3](ROADMAP.md#v03--small-signal-vendor-models) |
| MOSFET `LEVEL=2` | 1 | 1 | not in the plan |
| `.control` blocks, in the files only | 12 | | refused in [v0.4](ROADMAP.md#v04--everyday-netlists) |
| `.options` or `.option`, in the files only | 5 | | [v0.4](ROADMAP.md#v04--everyday-netlists) |

Nonlinear expressions matter most in this set. The circuits that need them use `?:`, `if()`,
`min()`, `max()`, `abs()` and logical operators for comparators, limits and timers, not for models
from a manufacturer. With linear expressions in their place, the four decks run. `RB`, `RC` and `RE`
alone do not help any of the four circuits in strict mode: `class_ab` then stops at `NF`,
`rca3040` at `va 50`, `colpitts` at its supply capacitor and `thermistor_transmitter` at
`r='...'`.

Some of these features are already in the version branches: `RB`, `RC` and `RE` in v0.3
([#228](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/228)) and nonlinear B sources in v0.6
([#231](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/231)). For the order of v0.3 to v0.7,
the set suggests to bring the nonlinear B sources of v0.6 directly after v0.3, and to add `NF` and
`NR` to v0.3. This is a proposal to the owner, and the [roadmap](ROADMAP.md) is unchanged.

The refused circuits were also run in a form that both programs accept. These runs are not part of
the counts.

- With the resistances and the substrate capacitance of the models as separate parts, `rca3040`,
  `photodiode_pixel` and, without its supply capacitors, `colpitts` agree with ngspice. The
  transient run of `class_ab` agrees too. `rca3040` also needs `IS=1e-16`, the
  [default of ngspice](NGSPICE.md#known-differences). Without it a node is 59 mV off.
- The bias of the output stage of `class_ab` is then up to 29 mV off, because
  [`GMIN` is in another place](NGSPICE.md#bjt-knee-currents-and-base-leakage). ngspice gives the
  values of SPICECraft with 1 pS from each node to ground.
- With `LEVEL=1` in both programs `mosamp2` agrees, and with linear amplifiers
  `thermocouple_frontend` agrees.

## Run the check

```sh
python3 scripts/external_check.py --binary target/release/spicecraft
python3 scripts/external_check.py --binary target/release/spicecraft --ngspice /path/to/ngspice
```

The first command compares with the ngspice values in
[`recorded.json`](scripts/external/recorded.json). The second one also checks these values.
`scripts/check.sh --reference` runs it. The check fails if a file has changed or if a deck does
worse than recorded. It also fails if a deck does better, because the counts on this page are then
wrong: record the new state with `--record` and correct the page. If only the text of a message has
changed, it prints both texts and passes. The check needs a release build, because one deck takes
200,000 steps.

The files are data from strangers. ngspice can run shell commands from a `.control` block and open
files. The script therefore never gives it the original file. It removes `.control` blocks and
comment lines, and refuses unknown cards, code models, every card with the word `file` and includes
from outside the folder of the deck. It downloads nothing.

A measurement in `decks.json` is a name, a voltage and its arguments: `value V X`, `gain V F`,
`phase V F`, `mean`, `rms`, `max`, `min` or `swing V START STOP`, `event V LEVEL DIRECTION COUNT
START` and `frequency V LEVEL START STOP`.

## Decks that were not taken

Only the address and the SHA-256 are kept.

| Deck | Reason | SHA-256 |
|---|---|---|
| [ne555_astable.spice](https://github.com/arcticoder/lab/tree/f9ec45930c345108b0b9b476c48282250bc9b001/oscillators/ne555_astable) and others | CERN-OHL-P for the netlists, MIT for the repository | `7fcabc3c2a544fbb5633c31065be4828b589aaae76499a3053f650977592e915` |
| [smps_buck_vm1.cir](https://github.com/jangenoe/InteractieveCursus/blob/f5e0628565efa29c878200d052335fbc9df57107/AnalogeElektronica2/simul/smps_buck_vm1.cir) | The text comes from another website, not from the owner of the repository | `f33ad7e092a7d77b765881768d4678039fe65adc3429deec6160e3f6488eb45c` |
| [classE.sp](https://github.com/jangenoe/InteractieveCursus/blob/f5e0628565efa29c878200d052335fbc9df57107/ToegepasteAnalogeElektronica/simul/classE.sp) | Transistor model from a manufacturer | `118e70a1d06ac5273241b3c9ad0fa53c3dd65e2529e67ca2d2a7160c67e2d9ec` |
| [amplificador.spice](https://github.com/IPrometheusI/AudioAmplifier/blob/442e2d9dbdf3a4bc88cba4b6421f4d255eed5696/v1/simulacion/amplificador.spice) | Transistor models from a manufacturer | `c2fcad8adcc04edc444502573da4d0495e1714474ae9cba56f28c619aef81c77` |
| [komparator.cir](https://github.com/MaxClerkwell/naive-diff-amp-comperator/blob/6254bdc5e07931a8d1beed4b092d4d4a9de85f82/komparator.cir) | Transistor model from the library of LTspice | `3d8bd767c5d412696e9ba966793a670fe0841c06692fdea3175e502eb43ee67f` |
| [LoadCellConditioning.cir](https://github.com/SimonDaniel605/Development-of-a-Resistojet-Thruster/tree/8d32f143fd77b9c1307a1577d01917c9cb44ed62) | Needs amplifier models from two manufacturers | `0743a4157cbfd1a6cddf524aea3fa37695b8a8c83478cbb367f6a9ca0280c984` |

## Macromodels in the tests

Three macromodels in [`spice-core/tests/common`](spice-core/tests/common) are our own work under the
[license of this repository](LICENSE). They describe no real product. We chose the data and
calculated the values from published equations. The head of each file has the same calculation.

The amplifiers follow G. R. Boyle, B. M. Cohn, D. O. Pederson and J. E. Solomon, "Macromodeling of
integrated circuit operational amplifiers", IEEE Journal of Solid-State Circuits, SC-9, 1974. VT is
25.865 mV.

| Data | [Bipolar inputs](spice-core/tests/common/bipolar_input_amplifier.cir) | [JFET inputs](spice-core/tests/common/jfet_input_amplifier.cir) |
|---|---|---|
| Supplies, supply current IQ | ±12 V, 1.4 mA | ±14 V, 1.8 mA |
| Slew rate SR | 1.2 V/µs | 8 V/µs |
| Gain bandwidth F, DC gain A | 3 MHz, 200,000 | 4 MHz, 250,000 |
| Compensation CC, gain node RG | 20 pF, 200 kΩ | 18 pF, 250 kΩ |
| Phase of the second pole φ, common-mode rejection | 20°, 90 dB | 25°, 86 dB |
| Input current IB, offset VOS | 80 nA, 1 mV | 80 pA, 0 |
| Output resistances ROUT, RDRIVE | 40 Ω, 60 Ω | 35 Ω, 75 Ω |
| Current limit ISC, swing | 25 mA, ±10.5 V | 30 mA, ±12.5 V |
| Clamp gain K | 10 | 20 |

| Value | Equation | Bipolar inputs | JFET inputs |
|---|---|---|---|
| Pair current IT | SR · CC | 24 µA | 144 µA |
| Load R of the pair | 1 / (2π F CC) | 2.653 kΩ | 2.21 kΩ |
| BF | (IT/2) / IB | 150 | |
| Emitter resistors | BF/(BF+1) · (R − 2 VT/IT) | 494 Ω | |
| Ratio of the saturation currents | exp(VOS / VT) | 1.0394 | |
| BETA | 1 / (2 IT R²) | | 711 µA/V² |
| IS of the gate junctions, two for each gate | IB / 2 | | 40 pA |
| Tail source | IT (BF+1)/BF, or IT | 24.16 µA | 144 µA |
| Tail resistor | 200 V / tail source | 8.28 MΩ | 1.39 MΩ |
| CP | CC/2 · tan φ | 3.64 pF | 4.2 pF |
| GD | 1 / R | 377 µS | 452 µS |
| GCOM | GD / rejection | 11.9 nS | 22.7 nS |
| FO | A R / RDRIVE | 8.84E6 | 7.37E6 |
| IX | IT FO − ISC | 212 A | 1061 A |
| IS of the clamps | IX exp(−ROUT ISC / VT) | 3.43 fA | 2.48 fA |
| Clamp voltage VK | supply − swing + VT ln(IT / K / IS) | 2.027 V | 2.064 V |
| Supply resistors | (total supply) / (IQ − IT) / 2 | 8.72 kΩ | 8.45 kΩ |

The equation for BETA comes from the square law of the JFET. Three parts are not in the paper: the
output stage senses the current of the gain node, its reference is half the supply, and a clamp diode
that conducts reduces the drive of the gain node by K times its current. ngspice 44.2 gives these data
for the finished circuits. The input current of the JFETs includes about 15 pA through its `GMIN`:

| Measured with ngspice | Bipolar inputs | JFET inputs |
|---|---|---|
| Slew rate, rise and fall | 1.21 and 1.19 V/µs | 8.01 and 8.19 V/µs |
| Gain × frequency at 100 kHz | 2.99 MHz | 4.01 MHz |
| Gain at 1 Hz | 197,000 | 245,000 |
| Input current, follower output at 0 V input | 79.7 nA, 1.02 mV | 95 pA, 0.06 mV |
| Current limit, swing | 25.0 mA, ±10.5 V | 30.0 mA, ±12.5 V |

The [power MOSFET](spice-core/tests/common/mosfet_switch.cir) is for 60 V and has a threshold of
2.8 V. Its on resistance at 10 V is 12 + 6 + 1000 / (25 · 7.2) = 23.6 mΩ. The gate-drain capacitance
is an oxide capacitor of 2.2 nF in series with the depletion capacitance of a diode,
1.5 nF / (1 + V / 0.6 V)^0.6. This gives 0.89 nF at 0 V and 151 pF at 24 V. ngspice measures
23.6 mΩ, 0.892 nF and 150.6 pF.

These files replace three others whose values or structure came from vendor models without a known license. The Git history still has them:

| Removed file | Probable origin (not proven) | First commit on `main` |
|---|---|---|
| `tl07x.cir` | TL084 macromodel of Texas Instruments of 1989, file `TL084.301` in [sloj071](https://www.ti.com/lit/zip/sloj071) | `2a15277` |
| `boyle.cir` and the matrix `clamped_amplifier.txt` | uA741 in the evaluation library of PSpice for the first, TL084 for the matrix | `bebbfc9` |
| `power_mosfet.cir` | MOSFET models made with MODPEX, such as the [IRFL024Z](https://www.infineon.com/assets/row/public/documents/24/50/irfl024z.spi) | `22ffcc4` |
