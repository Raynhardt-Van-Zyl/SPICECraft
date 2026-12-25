# Changelog

## v0.3, not released

These changes come after those of the [next section](#v003-not-released).

### Changed results

- `RB`, `RC` and `RE` of a bipolar transistor have an effect. Before, the default mode ignored them and strict mode refused them. A collector had 0.023 V, now 2.117 V. `.PZ` now finds the roots of more circuits, but stops a little more often for transistors with these resistances. With a MOSFET near its threshold or a node that only leakage currents hold in the same circuit, an operating point or the start of a transient run can stop with "Convergence failed", as with resistors outside the model. ([#164](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/164))
- `XTF`, `ITF` and `VTF` of a bipolar transistor have an effect: the transit time grows with the current and the collector voltage. Before, the default mode ignored them and strict mode refused them. A 2N3906 stage at 100 MHz had a gain of 3.48, now 2.10. `.DISTO` with `TF` and `XTF` returns an error. ([#237](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/237))
- If a card of a bipolar transistor gives two names for one parameter, the last one wins. Before, `VJE`, `VJC`, `MJE` and `MJC` won over `PE`, `PC`, `ME` and `MC`, and `ISE` and `ISC` over a later `C2=0` or `C4=0`. A nonzero `C2` or `C4` before `ISE` or `ISC` is accepted. Before, it was an error. ([#237](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/237))
- `ISE` and `ISC` of a bipolar transistor above 1e-4 are factors of `IS`, as in ngspice. Before, they were amperes. With `ISE=6.734`, as the data sheet of the 2N3904 prints it, a collector had 10.0 V, now 9.18 V. For the old result, divide the value by `IS`. ([#237](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/237))
- A negative `XTF`, `ITF` or `VTF`, or a `VTF` below 1e-100 V other than zero, is an error in the default mode too. Before, the default mode ignored the field with a warning. ngspice accepts negative values. ([#237](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/237))

### New features

- Strict mode runs the 2N3904 and 2N3906 cards of Fairchild without a change. It also accepts `PTF=0`, `CJS=0`, `XCJC=1`, `NF=1`, `NR=1`, `NKF=0.5`, `KF=0` and `AF=1` on a bipolar transistor. ([#237](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/237))
- `C2` and `C4` of a bipolar transistor work as second names of `ISE` and `ISC`. Before, a nonzero value was an error. ([#237](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/237))

### Rust API

- In a circuit from a netlist, a transistor with `TF` and `XTF` is not a `BJT` element, so `downcast_ref::<BJT>()` returns `None`. ([#237](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/237))

## v0.0.3, not released

These changes come after those of the [next section](#v002-not-released). The changed
results correct errors of the time steps and of operating points. No option restores the old values.

### Changed results

- A capacitor current or an inductor voltage no longer alternates after a corner of a `PULSE` or `PWL` source. `.MEAS RMS` of a current of 1 A gave 1156 A, now 1.000 A. ([#147](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/147), [#201](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/201))
- A `PULSE` edge without a duration is a jump in every circuit. In a circuit without a capacitor or inductor, `.MEAS` 0.1 µs before such an edge gave 0.27 V, now 1 V. ([#200](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/200))
- An operating point with a MOSFET or JFET at its threshold could be volts wrong. With a `PMOS(VTO=-1 KP=100)` behind a diode and a bipolar transistor a node had 1.953 V, now 0.780 V. A few such circuits now stop with an error, and a few can still be wrong. ([#213](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/213))

### Corrected faults

- A transient run with a saturated bipolar transistor behind resistors of about 1 Ω no longer stops with `transient solve failed` when a threshold switch changes anywhere in the circuit, where edges of two sources meet, where another edge is within about 0.1 ns of an edge without a duration, or if the saved time starts or ends at an edge. ([#221](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/221))
- The transient run of a rectifier bridge whose winding has no path to ground no longer stops while the bridge blocks. ([#204](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/204))
- A transient run that can only find its start through leakage currents no longer stops there with "Convergence failed", for example with a cascode of blocking transistors. A few such circuits still stop. ([#210](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/210))
- The operating point of a long chain of bipolar inverters no longer stops, for example with "DC solution residual is too large" or "Singular matrix". Of 1,596 chains with 2 to 60 stages and resistors at each terminal, 415 stopped, now none. A ring of such stages can still stop. ([#223](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/223))

### New features

- `--tran-max-steps N` changes the limit of 100,000 accepted time steps. In Rust, use `SimulationSession::set_transient_max_steps`. ([#149](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/149), [#199](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/199))

## v0.0.2, not released

This section lists the changes since tag `v0.0.1`. The default mode is the CLI without `--strict`.
A "deck" is a netlist file. The old and new results in the first two groups come from small decks
that ran on `v0.0.1` and on `main`. Only the old `.FOUR` value comes from the build just before
its change. The results under "Rust API" come from the pull requests.
The devices and forms that you can use are in the [README](README.md#supported-devices). For
differences from ngspice 44.2 see [NGSPICE.md](NGSPICE.md#known-differences).

### Changed results in the default mode

Values and nodes

- `GND` in any case is now node 0. A 10 V divider returned to `gnd` gave 0.58 µV, now 5 V. To keep a separate net, rename it. ([#189](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/189))
- Node names ignore ASCII letter case. A divider that wrote `input` and `INPUT` gave 0 V, now 0.5 V. To keep two nets, use two different names. ([#56](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/56))
- Grouped nodes such as `R1 (a o) 1k` connect to `a` and `o`. They made new nets before, so the divider gave 0 V, now 1.5 V. ([#185](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/185))
- A negative resistor keeps its sign. 1 V across 1 kΩ and −3 kΩ gave 0.75 V, now 1.5 V. For the old value, write the resistance without the sign. ([#187](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/187))
- A `K` card accepts an expression with spaces. `K1 L1 L2 {0.5 + 0.3}` was read as 0.5, now 0.8, so the secondary voltage changes from 0.5 V to 0.8 V. For the old value, write `0.5`. ([#55](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/55))
- `-x^2` means `-(x^2)`. With `x=3` it gave 9, now −9. For the old value, write `(-x)^2`. ([#194](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/194))
- The suffix `mil` is 25.4 µm. It was read as milli (1e-3). `R2 o 0 40mil` was 40 mΩ, now 1.016 mΩ. For the old value, write `m`. ([#192](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/192))
- A UTF-8 byte order mark no longer hides the first card. A 9 V divider gave 0 V, now 6 V. ([#193](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/193))
- A first line that names an undeclared device model is a title. `Diode clamp test circuit` added a diode, so 0.501 V is now 0.5 V. To add the diode, declare its model. ([#193](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/193))

Device models

- `BV`, `IBV` and `NBV` give a diode reverse breakdown. A 5.1 V clamp on 10 V gave 10 V, now 5.141 V. For the old result, remove the three fields. ([#96](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/96))
- `IKF`, `IKR`, `ISE` and `ISC` act on bipolar transistors. A 2N3904 with a 10 Ω load gave 3.702 V, now 4.568 V. For the old result, remove the four fields. A deck with an ideal source of 2 V straight across a junction of such a transistor can now stop with `transient solve failed`. ([#135](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/135))
- A `.MODEL` inside a subcircuit is local. Two cells with their own `DX` gave 0.752 V twice, now 0.397 V and 0.752 V. For one shared model, declare it at top level. ([#100](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/100))
- An omitted `ROFF` is 1 TΩ instead of 1 GΩ. An open switch into 1 GΩ gave 0.5 V, now 0.998 mV. For the old value, write `ROFF=1g`. ([#126](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/126))
- A `W` switch senses the current that enters the positive terminal of its source, as F and H do. A switch at 1 mA was open (4.995 V), now it is closed (4.995 mV). For the old sense, exchange the terminals of the sensing source. ([#126](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/126))
- `VH` and `IH` give a switch a hold band, and `ON` sets its first state. A falling 1 V control inside the band gave 1 V, now 0.5 V. For the old result, remove these fields. ([#127](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/127))

Transient analysis (these changes correct errors of the time steps; no option restores the old values)

- Finite `PULSE` ramps are resolved. A MOSFET drain after a 1 µs gate ramp was 4.000 V, now 4.833 V. ([#46](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/46))
- Damped `SIN` sources are resolved. An RC output 10 decay times after the start was 167 mV, now 0.499 mV. ([#61](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/61))
- An undamped `SIN` that starts at zero takes a short first step. An RLC output at 1 µs was 308.3 mV, now 307.96 mV. ([#85](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/85))
- `UIC` startup of one capacitor or inductor is resolved. An RC step after one time constant was 0.5 V, now 0.6321 V. An RL step was 0.5 V, now 0.3679 V. ([#68](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/68))
- `UIC` startup of several storage elements is resolved. A series RLC at 12 µs was 0.8772 V, now 0.7738 V. ([#82](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/82), [#89](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/89))
- `UIC` startup of coupled inductors is resolved. A secondary voltage at 20 ns was 0.3284 V, now 0.4273 V. ([#101](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/101))
- Switching instants are located between samples. A ramp that closes a switch into 1 nF gave 42.3 mV, now 54.7 mV. ([#120](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/120))
- Fast settling after a switch closes is resolved. A 100 fF load overshot to 1.111 V, now its peak is 1.000 V. ([#122](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/122))
- A junction that `UIC` forces far into conduction no longer reverses its charge. A 5 V step into a base ended at −3.7e68 V, now at 0.7147 V. ([#133](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/133))
- `.FOUR` integrates the lines between the samples. The DC value of a 1 V pulse with a duty of 1% was 0 V, now 10 mV. ([#198](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/198))

### Inputs that are now refused

In both modes. The value in parentheses is the result of `v0.0.1` for a small deck.

- `T` and `O` cards (transmission lines). `v0.0.1` did not connect the two ports (0 V at the far end). ([#195](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/195))
- The function `table()`. `{table(2,0,10)}` returned its second argument (0 V). ([#195](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/195))
- An unknown function on an `AC` card of the old form. `AC {nosuch(1)}` was read as zero (0 V). ([#195](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/195))
- `.IF`, `.ELSEIF`, `.ELSE` and `.ENDIF`. All branches were used at once (2.4 V instead of 4 V). ([#188](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/188))
- `.GLOBAL`. A subcircuit used its own node of the same name (0 V instead of 2.5 V). ([#188](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/188))
- `K` cards with a coupling outside −1 to 1 (1.18 V), an unknown coil (ignored), the same coil twice, a repeated pair or an invalid coefficient such as `k=.5` (read as 0). ([#55](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/55))
- Unclear node lists, such as `net(a,1)` (read as one name, 1.5 V) or `S1 (in,out) (c,0) SX` on the first line (new nets, 0 V). ([#131](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/131), [#185](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/185))
- Negative capacitors and inductors. The sign was dropped (−32.1° instead of +32.1° for a −1 µF low-pass filter). ([#187](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/187))
- `.NOISE` with a negative resistor. The sign was dropped (3.53 nV/√Hz). ([#187](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/187))
- `BV` that is zero or negative. The field was ignored. ([#96](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/96))
- `VH` or `IH` below zero. The field was ignored. ([#127](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/127))
- `.DISTO` with a bipolar transistor that sets `IKF`, `IKR`, `ISE` or `ISC`. The fields were ignored. ([#135](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/135))
- A sweep that moves the threshold `VTO` of a MOSFET through zero. The sign was ignored (4 V at both +1 V and −1 V). ([#191](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/191))
- A voltage source between `GND` and node 0. It is now a short circuit of the source. ([#189](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/189))

In strict mode only. Strict mode is new ([#49](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/49)). The default mode still runs these decks and prints a warning.

- A diode, bipolar transistor or MOSFET without a declared model. The default mode uses the default values (0.629 V for a diode at 1 V and 1 kΩ). ([#49](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/49))
- A word after `.OP`, such as `.op 5`. The default mode ignores the word. ([#205](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/205))
- Unknown directives such as `.OPTIONS`, and `.INCLUDE` without a supplied text. The default mode ignores the card. ([#49](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/49), [#125](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/125))
- A second analysis card. The default mode runs only the first one. ([#188](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/188))
- MOSFET card options other than `W`, `L`, `M`, `AD`, `AS`, `PD` and `PS`. `TEMP=125` has no effect in the default mode (4.000 V with and without it). ([#191](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/191))
- Depletion MOSFETs, and `VTO` together with `VT0`. The default mode uses the magnitude of `VTO`, and `VTO` before `VT0`. ([#191](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/191))
- `IT` or `IH` on an `SW` model, and `VT` or `VH` on a `CSW` model. The default mode uses `IT` or `VT` as the threshold and ignores `IH` or `VH`. ([#126](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/126))
- The number suffix `a`. The default mode reads `5A` as 5. ngspice reads 5e-18. ([#192](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/192))
- A first line that can be a title or a card, such as `Resistor in series 5`. The default mode adds a 5 Ω resistor. ([#193](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/193))
- Powers without a clear order, such as `2^3^2`. The default mode reads 512. ([#194](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/194))
- A minus before a name or brackets after an operator, such as `2*-x+1`. The default mode reads `2*(-x)+1`. ngspice reads `2*x-1`. ([#206](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/206))
- `PWL` points that are not in the order of time. The default mode sorts them, ngspice does not. ([#206](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/206))
- A call that connects a subcircuit pin named `gnd` to another net. The default mode treats it as an ordinary pin. ([#189](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/189))

### Known wrong results

These faults are still open on `main`. The issue or pull request shows the correction.

In both modes, without a message

- After a corner of a `PULSE` or `PWL` source, a capacitor current or an inductor voltage can alternate until the end of the run. `.MEAS RMS` of a current of 1 A gives 1156 A. `version/v0.0.3` corrects this. ([#147](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/147), [#201](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/201))
- In a circuit without a capacitor or inductor, `.MEAS` is wrong near a `PULSE` edge without a duration. 0.1 µs before the end of a 1 V pulse it gives 0.27 V. `version/v0.0.3` corrects this. ([#200](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/200))
- Small signals can be wrong if `.TRAN` has no maximum step. Beside a 400 V supply, a voltage of 0.994 V reads 1.016 V. Set [`TMAX`](ANALYSES.md#transient-step-control). ([#155](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/155))
- Large signals can be wrong at the start of a run without a maximum step. After a `PULSE` edge without a duration at time zero, or a `UIC` start with a diode, transistor or controlled source, the first step is one `TSTEP`. If `TSTEP` is as long as the time constant, a voltage of 0.632 V reads 0.5 V. Set [`TMAX`](ANALYSES.md#transient-step-control). ([#155](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/155), [#187](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/187))
- A `UIC` run can give a wrong junction voltage if a source of about 2 V or more drives a diode or a base through a capacitor without series resistance. With 3 V, a diode reads 0.243 V instead of 0.501 V. `TMAX` does not correct this. Add [10 Ω in series](ANALYSES.md#initial-conditions). ([#163](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/163))
- A switch can miss a control pulse that is shorter than a time step. Of ten pulses, five had an effect. Set `TMAX`. ([#157](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/157))
- Couplings of three or more coils that are impossible together are accepted. With 0.9, 0.9 and −0.9, a voltage reached −5.7e28 V. ([#160](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/160))
- A current source without a path to ground gives a voltage such as 1e9 V. ([#159](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/159))
- An operating point can be volts wrong if a MOSFET with a large gain (`KP`·W/L from about 5 A/V²) rests at its threshold and only leakage currents flow there. A `.DC` sweep and analyses such as `.AC` that start from this bias are also wrong. A node has 1.953 V instead of 0.781 V with 3.2 V across a diode, a bipolar transistor and a `PMOS(VTO=-1 KP=100)` with W = L. `version/v0.0.3` corrects most cases. A resistor of 1 GΩ from this node to ground also helped, and gives 0.626 V there. ([#213](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/213))
- The middle node of two blocking diodes in series, and a junction at the start of a `UIC` run, have [other voltages than in ngspice](NGSPICE.md#device-models). ([#163](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/163))

The run stops with an error, although the circuit is valid

- The transient run of a rectifier bridge whose winding has no path to ground can stop with `Convergence failed after 200 iterations` while the bridge blocks. `version/v0.0.3` corrects this. For a 325 V bridge, 10 MΩ from the winding to ground also helped. ([#204](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/204))
- A `UIC` run can stop with `transient solve failed` if a source of more than about 3 V drives a diode or a base through a capacitor without series resistance. Add [10 Ω in series](ANALYSES.md#initial-conditions). ([#135](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/135), [#163](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/163))
- A transient run with a bipolar transistor and resistors of about 1 Ω at its terminals can stop with `transient solve failed`. This happens when a threshold switch changes, even one without a connection to the transistor (29 of 40 random circuits), where edges of two sources meet (14 of 40), and where a source edge without a duration has another source edge within about 0.1 ns (all of 40 with 1 ps between them). `version/v0.0.3` corrects this. In these circuits, edges of 100 ps or longer that are at least 1 ps apart did not stop the run. Beside a switch it was rare without `TR` in the model, but the transistor then switches off too fast. ([#221](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/221))
- A transient run stops after 100,000 steps. `version/v0.0.3` adds an option for a higher limit. ([#149](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/149), [#199](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/199))

In the default mode only, with a warning. Strict mode refuses these decks.

- `RB`, `RC` and `RE` of a bipolar transistor have no effect. A collector is at 0.023 V instead of 2.117 V. ([#164](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/164))
- An area on the card of a diode or bipolar transistor is not used. On a `Q` card, SPICECraft reads it as the model name and uses a transistor with default values. ([#165](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/165))
- A depletion MOSFET works as an enhancement MOSFET. ([#167](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/167))
- `TEMP` on a MOSFET card has no effect. An output is at 4 V instead of 4.21 V. ([#191](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/191))
- A subcircuit call with the definition name before the nodes is not connected. ([#172](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/172))

### New features

- `--strict` refuses input that the simulator does not support, with the source line. [DIALECT.md](DIALECT.md) lists the checks. ([#49](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/49), [#69](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/69))
- The default mode prints a warning on standard error for each input that it ignores or guesses. The results do not change. ([#205](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/205))
- `--include NAME=FILE` supplies the text of `.INCLUDE` cards in strict mode. ([#125](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/125))
- `--workers N` runs `.AC`, `.STEP PARAM`, `.STEP TEMP` and Monte Carlo trials on up to 256 threads. ([#45](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/45), [#114](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/114))
- `--monte-carlo` runs repeatable random trials with a seed, a tolerance and an optional limit. ([#81](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/81), [#92](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/92))
- `--ac-probe` and `--tran-probe` write only the selected voltages and currents, while the analysis runs. ([#65](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/65), [#78](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/78))
- `--tran-stats` prints step counts, and `--tran-min-step` sets the minimum time step. ([#103](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/103), [#109](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/109))
- Subcircuits accept parameters with default values and local `.PARAM` cards. `v0.0.1` stopped with an error. ([#134](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/134))
- `.STEP PARAM` accepts decks with switches. ([#127](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/127))
- Subcircuits accept `S` and `W` switches. ([#128](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/128))
- E, F, G and H sources accept linear `POLY(n)` forms. ([#130](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/130))
- `I(B1)` gives the current of a behavioral voltage source, and F and H sources in a subcircuit can sense it. ([#71](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/71), [#75](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/75))
- `$` and `//` after a space start a comment. `v0.0.1` stopped with an error. ([#193](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/193))
- An error for a loop of voltage sources names the sources and nodes of the loop. ([#66](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/66))
- An operating point that does not converge names the node that still moved and the parts connected to it. ([#129](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/129))
- Example studies in Python: RC filter, divider yield and coupled windings. ([#73](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/73), [#92](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/92), [#105](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/105))

### Corrected faults

- Operating points that failed now converge: a current-driven MOSFET follower ([#62](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/62)), a CMOS follower and an operational amplifier model ([#129](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/129)), and a power MOSFET model ([#136](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/136)).
- `.AC` accepts a solution whose remaining error is only rounding noise. ([#132](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/132))
- Reuse of one sparse solver for another matrix size no longer causes a panic. ([#44](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/44))
- Refined DC and AC solutions are the same in repeated runs. ([#90](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/90))
- Strict import checks the local models of each repeated subcircuit call. It missed some at random. ([#186](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/186))
- The Python studies write UTF-8. On Windows, a redirected output stopped at a character such as `−`. ([#196](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/196))
- Two tests pass on a Windows checkout. ([#123](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/123))

### Rust API

Changes that can stop existing code from compiling

- `Diode` has the new public fields `bv`, `ibv` and `nbv`. Use `Diode::new` or `Diode::with_params`. ([#96](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/96))
- `SubcircuitSpec` has the new field `models`. Use `Vec::new()` if there are no local models. ([#100](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/100))
- `ComponentPayload` has the new variant `InitiallyOnSwitch`. Add it to an exhaustive `match`. ([#127](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/127))
- `IntegrationHistory::accept_charge` has the new argument `conducting`. ([#133](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/133))

Changes of behavior

- In a circuit from a netlist, a transistor with `IKF`, `IKR`, `ISE` or `ISC` is not a `BJT` element, so `downcast_ref::<BJT>()` returns `None`. ([#135](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/135))
- `MonteCarloAnalysis::run` draws one random seed for the whole run. It read the clock for each value, so neighbouring parts could get linked values. ([#197](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/197))
- `WorstCaseAnalysis` solves the sets that it returns. A 10 V divider with a tolerance of 0.2 gave 4 V and 6 V, now 3.2 V and 7.2 V. ([#197](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/197))
- `Circuit::get_node_voltage` is deprecated. It always returned the initial value, 0 V. Use `engine::real_node_value`. ([#197](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/197))
- Circuits from a netlist look up nodes without regard to ASCII case. `Circuit::new` and `NodeTable::new` still compare exact names. ([#56](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/56))
- The sparse solver no longer starts its own threads. The Cargo feature `parallel-faer` restores them. ([#113](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/113))

Additions

- `SimulationSession::from_netlist_strict` and `from_netlist_strict_with_includes`, with `parser::IncludeSources`. ([#49](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/49), [#125](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/125))
- `parser::parse_prepared_netlist_strict` and `parse_prepared_netlist_strict_with_includes` do the same checks and return the prepared netlist. ([#49](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/49), [#125](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/125))
- `parser::netlist_warnings` lists what the default mode ignores or guesses. ([#205](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/205))
- `SimulationSession::set_sweep_workers`, and `analysis::SweepExecutor` for single analyses with `ACAnalysis::run_with_executor`, `ParamSweepAnalysis::sweep_prepared_with_executor` and `sweep_step_with_executor`. ([#45](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/45))
- `visit_ac`, `visit_transient` and `visit_transient_with_counts` pass each result to a callback, which can stop the run. ([#63](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/63), [#74](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/74), [#103](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/103))
- `MonteCarloAnalysis::run_with_random_seed` also returns its seed. ([#197](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/197))
- `set_transient_min_step`, `run_seeded_monte_carlo` and `MonteCarloAnalysis::run_seeded`. The last two return `SeededMonteCarloResult`. ([#81](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/81), [#109](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/109))
- `analysis::dc::voltage_source_loop` and `convergence_failure` give the cause of a failed operating point. ([#66](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/66), [#129](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/129))
- `export` functions that write selected AC and transient signals, step counts and Monte Carlo trials. ([#65](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/65), [#78](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/78), [#92](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/92), [#103](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/103))
- `circuit::HystereticSwitch`. ([#127](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/127))

### Performance

The factors come from the pull requests. They hold for the measured circuits and one computer.

- AC sweeps of large circuits reuse one matrix layout for all frequencies. ([#48](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/48), [#51](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/51), [#67](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/67))
  Factors: 1.4 to 2.7 for RC, 2.0 to 3.5 for RL and RLC, 1.2 to 3.3 with devices or controlled sources. ([#80](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/80), [#83](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/83), [#104](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/104), [#107](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/107), [#111](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/111), [#112](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/112), [#117](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/117))
- The check of each AC solution is about 3 times as fast ([#60](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/60)). The check of DC and transient solutions is 1.8 to 2.3 times as fast ([#98](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/98), [#102](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/102)).
- Transient runs of large linear circuits reuse the factored matrix, by a factor of 1.1 to 1.3. ([#88](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/88), [#94](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/94))
- `.TF` and linear `.DC` source sweeps factor the matrix once. ([#50](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/50), [#52](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/52))
- Large circuits need fewer copies while the equations are built. ([#47](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/47))
- Optional and off by default: the Cargo features `experimental-dc-batch` ([#99](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/99)) and `experimental-ac-scalar` ([#110](https://github.com/Raynhardt-Van-Zyl/SPICECraft/pull/110)).
