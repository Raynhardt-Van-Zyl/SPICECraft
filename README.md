# SPICECraft

A standalone SPICE simulation kernel written in Rust.

The `spice-core` crate parses SPICE-style netlists, assembles executable circuits, and runs
analyses including DC operating point, AC frequency response, and transient simulation. Rust
clients can use `spice_core::engine::SimulationSession` to load a netlist, run an analysis, and
read named circuit values. The API is pre-alpha and may change.

Read the [simulation roadmap](ROADMAP.md) for the status, the known limits and the
order of the remaining work. The [change log](CHANGELOG.md) lists the changed results since
`v0.0.1` and the known wrong results. Follow
[delivery on GitHub](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/31).

## Run a netlist

With stable Rust, run the [RC filter](spice-core/examples/rc_lowpass.cir) from
the repository root and save its response in CSV format.

```sh
cargo run --locked --quiet --bin spicecraft -- spice-core/examples/rc_lowpass.cir > response.csv
```

To read from standard input, use `-` as the filename.

```sh
printf 'V1 in 0 9\nR1 in out 1k\nR2 out 0 2k\n.OP\n' | cargo run --locked --quiet --bin spicecraft -- -
```

The divider gives approximately 9 V at `in` and 6 V at `out`. The command writes a
header and numeric rows to standard output. Errors go to standard error with a
nonzero exit status. Without `--strict`, the command also prints a line that starts with
`spicecraft: warning:` for each card, field or option that it ignores or guesses, and
still runs. [`netlist_warnings`](spice-core/tests/netlist_warnings.rs) returns the same
list in Rust. Run `cargo build --locked --release --bin spicecraft` to build
`target/release/spicecraft` for repeated use.

The command runs the analyses of the deck. It supports `.OP`
(the default), `.DC`, `.AC`, `.TRAN`, `.TF`, `.NOISE`, `.PZ`, `.SENS`, `.DISTO` and DC sweeps with `.STEP PARAM`
or `.STEP TEMP`.
A `.STEP`, `.MEAS` or `.FOUR` card may accompany its analysis. Both modes refuse `.IF` and
`.GLOBAL`. The command does not execute `.CONTROL` blocks.
Add `.TEMP 85` to select an operating temperature of 85 °C for bias and thermal noise.

A deck may contain several analyses. They run in the order of their cards, and each gives its
own table below a title line.

```sh
printf 'V1 in 0 DC 9 AC 1\nR1 in out 1k\nC1 out 0 1n\n.OP\n.AC DEC 5 1k 1Meg\n.TRAN 10n 5u\n' | \
  cargo run --locked --quiet --bin spicecraft -- -
```

The titles are `# analysis 1 of 3 (.OP)`, `# analysis 2 of 3 (.AC)` and `# analysis 3 of 3 (.TRAN)`,
with an empty line between the tables. A failed analysis is named on standard error, the later
ones still run and the exit status is 1. See
[several analyses](ANALYSES.md#several-analyses-in-one-deck) for reports, probes and the Rust API.

Use `--raw FILE` to write an ASCII RAW file for a waveform viewer instead of CSV. It holds one plot
for each analysis, with the node voltages and the currents of voltage sources and inductors, such as `i(V1)`.

```sh
cargo run --locked --quiet --bin spicecraft -- --raw rc_lowpass.raw spice-core/examples/rc_lowpass.cir
```

The file changes only if every analysis succeeds. The ngspice command `load rc_lowpass.raw` reads it.
See [RAW files](ANALYSES.md#raw-files-from-the-command-line) for the names, units and limits.

Run the [diode temperature sweep](spice-core/examples/diode_temperature.cir) to
see the junction voltage fall from 0.692888 V at 27 °C to 0.596611 V at 85 °C.

```sh
cargo run --locked --quiet --bin spicecraft -- spice-core/examples/diode_temperature.cir
```

The [Pt100 example](spice-core/examples/pt100.cir) drives a platinum resistance
thermometer with 1 mA. Its voltage rises from 100 mV at 0 °C to 138.5055 mV
at 100 °C. The resistor model specifies the reference temperature and both
temperature coefficients.

```sh
cargo run --locked --quiet --bin spicecraft -- spice-core/examples/pt100.cir
```

## Supported devices

The first letter of a card selects the device.

| Letter | Device | Models and limits |
| --- | --- | --- |
| `R` | Resistor | Value with optional `TC1` and `TC2`, or a value and an `R` model with `TC1`, `TC2` and `TNOM` |
| `C`, `L` | Capacitor, inductor | Value and optional `IC=`. No models |
| `K` | Coupled inductors | Two inductors per card |
| `V`, `I` | Independent source | See [source forms](#source-forms) |
| `E`, `F`, `G`, `H` | Controlled source | See [source forms](#source-forms) |
| `B` | Behavioral source | See [source forms](#source-forms) |
| `D` | Diode | `D` with [charge](ANALYSES.md#diode-charge-and-reverse-recovery) and [breakdown](ANALYSES.md#reverse-diode-breakdown). No area on the card |
| `Q` | Bipolar transistor | `NPN` and `PNP`. No terminal resistances and no area on the card |
| `J` | [JFET](ANALYSES.md#junction-field-effect-transistors) | `NJF` and `PJF`, level 1 only. No terminal resistances |
| `M` | MOSFET with four terminals | `NMOS` and `PMOS`, level 1 only. No terminal resistances or [depletion devices](ANALYSES.md#mosfet-threshold) |
| `S`, `W` | Switch controlled by a voltage or a current | `SW` and `CSW` with a [hold band](ANALYSES.md#switch-hysteresis) |
| `X` | [Subcircuit](#subcircuits) call | Definition name after the nodes, then optional parameters |

Transmission lines (`T` and `O`), BSIM and other MOSFET levels above 1, `VDMOS`
models and digital parts are not supported. Vendor models often need one of
these or a model parameter that is not supported. Run a new deck with
`--strict`. It names the line of an undeclared model or of an unsupported model
parameter. The [dialect matrix](DIALECT.md) shows the tested forms.

The fields of each model and their [default values](ANALYSES.md#default-values) are in the
analysis guide. Some defaults and forms [differ from ngspice](NGSPICE.md#known-differences).

### Source forms

Square brackets mark optional parts. Values can be numbers, parameters or expressions in
braces.

| Source | Form |
| --- | --- |
| `V`, `I` constant | `V1 a 0 5` or `V1 a 0 DC 5` |
| `V`, `I` for `.AC` and `.NOISE` | `AC magnitude [phase]`, phase in degrees |
| `V`, `I` for `.DISTO` | `DISTOF1 magnitude [phase]` |
| `V`, `I` sine | `SIN(offset amplitude frequency [delay [damping [phase]]])` |
| `V`, `I` pulse | `PULSE(first second [delay [rise [fall [width [period]]]]])` |
| `V`, `I` points | `PWL(time1 value1 [time2 value2 ...])`, in the order of time |
| `E`, `G` | `E1 p n cp cn gain` or `E1 p n POLY(k) cp1 cn1 ... p0 p1 ...` |
| `F`, `H` | `F1 p n Vsense gain` or `F1 p n POLY(k) Vsense1 ... p0 p1 ...` |
| `B` | `B1 p n V=expression` or `I=expression` |

- One `V` or `I` card can have a DC value, an `AC` clause, a `DISTOF1` clause and one waveform.
- `POLY` sources must be [linear](ANALYSES.md#polyn-sources).
- An expression of a `B` source can use `V(a)`, `V(a,b)`, `I(source)`, `TIME` and
  parameters. It must be [linear in the voltages and currents](#subcircuits). Parameters and
  `TIME` can also stand in `sin`, `cos`, `tan`, `atan`, `atan2`, `sinh`, `cosh`, `tanh`, `exp`,
  `ln`, `log`, `log10`, `sqrt`, `abs`, `min`, `max`, `pwr`, `pwrs` and `if(c,a,b)`. `log` is the
  natural logarithm. `if` gives `a` unless `c` is zero. There are no comparisons such as `<`.
- Not supported: `EXP`, `SFFM`, `AM`, `SINE`, waveforms without parentheses, a `V` or `I` card
  without a value, `VALUE`, `TABLE` and `LAPLACE`.

## Check a deck before simulation

The [strict dialect matrix](DIALECT.md) pairs supported and rejected forms
with runnable decks, expected CSV values and diagnostics.

Use `--strict` when bringing a self-contained circuit into SPICECraft. For
example, the following command reports the missing model on line 2 and
writes no CSV.

```sh
printf 'I1 0 x 1m\nD1 x 0 Unknown\n.op\n' | cargo run --locked --quiet --bin spicecraft -- --strict -
```

Strict mode checks directives, requires declared device models, rejects
unsupported model parameters such as diode `TCV`, and
stops at the first `.END`. Put a title on a `.TITLE` or comment line, see
[the first line](#the-first-line).
The CLI reads only the requested input and any file you bind to an include
name. For example, the [split clamp](spice-core/examples/includes/clamp.cir)
takes its subcircuit and diode model from two shared files.

```sh
cargo run --locked --quiet --bin spicecraft -- --strict \
  --include parts/clamp.inc=spice-core/examples/includes/parts/clamp.inc \
  --include parts/diodes.inc=spice-core/examples/includes/parts/diodes.inc \
  spice-core/examples/includes/clamp.cir
```

The rail settles at 5.140889 V. The name on the left is the include path
resolved from the deck's directory. `parts/clamp.inc` asks for `diodes.inc`,
so that text is bound as `parts/diodes.inc`. An include that you did not bind
is an error, even if the file exists.
See [supplied includes](ANALYSES.md#supplied-includes) for the limits. Combine `--strict` with
`--workers N` in either order before the path or `-`.

The default parser still accepts some undeclared models, skips unrecognized
directives and can read cards after `.END`. Both modes support
[diode breakdown](ANALYSES.md#reverse-diode-breakdown) with `BV`, `IBV` and
`NBV`. See [strict input](ANALYSES.md#strict-input) for the Rust API, scope and limits.

## Run independent sweep points on multiple cores

A single worker is the default. For a larger AC, `.STEP PARAM` or `.STEP TEMP`
sweep, try a worker count that fits your CPU and memory budget. For example, to
compute a filter's cutoff from independent AC solutions, run

```sh
cargo run --release --locked --quiet --bin spicecraft -- --workers 4 spice-core/examples/rc_cutoff.cir
```

A Rust client can call `session.set_sweep_workers(4)?` before running a
`SimulationSession`. The pool is private to the session. Set the count back
to 1 to execute on the caller thread. Temperature steps can use multiple
workers on an unchanged prepared session. After mutable circuit access
they use the live circuit on the caller. Small sweeps may finish faster
with a single worker. See the [temperature measurements](benchmarks/temperature.md).
For a large frequency sweep, [visit AC results](ANALYSES.md#incremental-ac-results)
on the caller thread and stop when a probe crosses a threshold.
See the [execution details](ANALYSES.md#sweep-workers) and
[reproducible benchmarks](benchmarks/README.md).

## Repeat a Monte Carlo study

This [divider](workflows/divider_yield/divider.cir) has a nominal output
of 5 V. Give the 10 V supply and both resistors independent uniform ±5%
variation and count how often the output stays at or below 5.1 V.

```sh
cargo build --locked --release --bin spicecraft
target/release/spicecraft --strict --workers 4 --monte-carlo out \
  --runs 1024 --tolerance 0.05 --seed 42 --upper-limit 5.1 \
  workflows/divider_yield/divider.cir > trials.csv
```

For this seed, 723 of 1,024 trials pass (70.6%). Changing the worker count
to 1 reproduces the same rows. The supply varies along with the resistors.
Use [the study guide](ANALYSES.md#seeded-monte-carlo) for the draw sequence,
supported devices, CSV columns and limits. The [Python divider client](workflows/divider_yield)
replays every draw against the analytical divider equation and reports yield.

## Stream selected AC probes

To process a long sweep as it runs, specify each desired column in order.
This example emits output magnitude in volts, phase in radians and the real
component of supply branch current in amperes.

```sh
target/release/spicecraft --strict --workers 4 \
  --ac-probe 'V(out)' --ac-probe 'VP(out)' --ac-probe 'IR(V1)' \
  spice-core/examples/rc_lowpass.cir
```

The probes apply to each `.AC` of the deck, which must have no `.MEAS AC`. A
calculation error can leave earlier rows on standard output. Check the exit status before using a CSV
as a complete sweep. See [probe syntax and units](ANALYSES.md#selected-ac-columns)
and the [memory comparison](benchmarks/README.md#selected-ac-probes).

A [Python example](workflows/rc_lowpass/README.md) compares all 21 samples
with the ideal RC response and plots gain and phase. It estimates a cutoff
of 159.126 Hz from the sweep, compared with 159.155 Hz analytically.

## Stream selected transient probes

This RC circuit starts with a discharged capacitor. Stream the output
voltage, signed supply current and voltage across the resistor as the
capacitor charges.

```sh
printf 'V1 in 0 1\nR1 in out 1k\nC1 out 0 1n\n.TRAN 100n 3u UIC\n' | \
  target/release/spicecraft --strict --tran-probe 'V(out)' \
  --tran-probe 'I(V1)' --tran-probe 'V(in,out)' -
```

Time is in seconds. The initial supply current is about −1 mA because
the source delivers current. The probes apply to each `.TRAN` of the deck, which
must have no `.MEAS TRAN` or `.FOUR`. Keep AC probes in a separate run. Check
the exit status before using the full trace. See [transient CSV](ANALYSES.md#selected-transient-columns) and the
[long ramp comparison](benchmarks/README.md#transient-memory-and-current-balance).

A plain `.TRAN` run keeps all samples in memory until it ends. On a long run,
use `--tran-stats` without probes to write the same columns as a stream.

### Inspect transient step counts

Use `--tran-stats` with a `.TRAN` to check how much work the solver
performed, with or without probes. Here a short initial interval matters
because the coupled windings have a 10 ns leakage mode.

```sh
target/release/spicecraft --strict --tran-stats --tran-probe 'V(s)' \
  --tran-probe 'I(L2)' - >windings.csv <<'SPICE'
* Resistively terminated windings
V1 in 0 1
R1 in p 1k
L1 p 0 1m
R2 s 0 1k
L2 s 0 1m
K1 L1 L2 .99
.tran 20n 2u UIC
.end
SPICE
```

CSV goes to standard output. The [step counts](ANALYSES.md#transient-step-statistics)
go to standard error. If `startup_at_minimum=true`, the controller
reached its minimum step before it could check the accepted initial
interval. Repeat with a finer initial step and compare the results.
The [winding study](workflows/winding_study) checks voltages and signed
currents against the two analytical decay modes at every saved time. Run
`python3 workflows/winding_study/winding_study.py` after a release build.
Use `--reverse` to reverse coupling or `--csv` to export the step study.

To keep the requested step and growth ceiling, lower only the adaptive
minimum with `--tran-min-step 1e-13` (seconds). Run the longer
[minimum step study](workflows/winding_study#keep-the-original-step-and-extend-the-run)
with `python3 workflows/winding_study/winding_study.py --sweep-minimum`.
At coupling 0.9999 the peak sampled voltage error fell from 7.301 mV to
0.868 µV over 2 µs, at a cost of 2,123 accepted intervals instead of 231.

## Compare diode recovery times

The [reverse recovery example](spice-core/examples/diode_recovery.cir) drives
two diodes from 1.5 V to −1 V. At the end of the ramp the diode with a 100 ns
transit time still measures +280 mV. The other measures −60 mV. The report
uses `TRIG` and `TARG` to measure the extra 22 ns before the stored-charge
diode crosses zero.

```sh
cargo run --locked --quiet --bin spicecraft -- spice-core/examples/diode_recovery.cir
```

## Measure capacitive coupling

In the [bipolar transistor example](spice-core/examples/bjt_capacitive_coupling.cir),
a 100 mV ramp at the collector couples through 4 pF to the base. The base
voltage peaks at 38.1 mV and falls to 14.0 mV one time constant later.

```sh
cargo run --locked --quiet --bin spicecraft -- spice-core/examples/bjt_capacitive_coupling.cir
```

The [BJT turn-off example](spice-core/examples/bjt_turnoff.cir) removes a
1 µA base current over 10 ns. A gain of 100 and a forward transit time of
10 ns give a 1 µs time constant for the stored charge. The collector starts
at 1.9 V and crosses 1.95 V at about 798 ns, well after the drive reaches
zero at 110 ns.

```sh
cargo run --locked --quiet --bin spicecraft -- spice-core/examples/bjt_turnoff.cir
```

The [Early-effect example](spice-core/examples/bjt_early.cir) sweeps the
supply from 1 V to 5 V with a fixed base voltage. At 5 V the collector
reads 4.530 V with `VAF=10 VAR=20` and 4.662 V with both parameters omitted.
Their difference shows the change in collector current through the 10 kΩ loads.

```sh
cargo run --locked --quiet --bin spicecraft -- spice-core/examples/bjt_early.cir
```

## Measure weak-signal distortion

Run the [biased diode](spice-core/examples/diode_distortion.cir) with a 1 mV
peak sinusoidal drive. At 100 Hz the junction develops about 64.1 nV of second
harmonic and 61.3 pV of third harmonic. The CSV reports each peak voltage and
its level in dB relative to the fundamental at the same node.

```sh
cargo run --locked --quiet --bin spicecraft -- spice-core/examples/diode_distortion.cir
```

## Find poles and sensitivities

Run the [differential RC example](spice-core/examples/rc_ports.cir) to see the
two poles and one zero of a voltage transfer, in radians per second.

```sh
cargo run --locked --quiet --bin spicecraft -- spice-core/examples/rc_ports.cir
```

For a DC sensitivity report, add `.SENS V(out)` to the divider in place of
`.OP`. The output includes the derivative of the voltage at `out` with respect
to each resistance and the input voltage.

For differential voltage, the [bridge example](spice-core/examples/bridge_sensitivity.cir)
uses `.SENS V(a,b)`. For load current, the [current sensitivity example](spice-core/examples/current_sensitivity.cir)
uses `.SENS I(Vsense)`. Its normalized results show that increasing the load
resistance by 1% lowers the current by about 0.818%.

## Simulate a JFET amplifier

This [common-source stage](spice-core/examples/jfet_amplifier.cir) uses a
10 V supply, a gate bias of −0.5 V and a 100 nF load capacitor. With a 1 V
AC drive the output magnitude falls as frequency rises. The DC output is
about 9.465 V.

```sh
cargo run --locked --quiet --bin spicecraft -- spice-core/examples/jfet_amplifier.cir
```

## Find threshold crossings

In the [RC threshold example](spice-core/examples/rc_crossings.cir), a 100 µs
input ramp drives a filter with a 100 µs time constant. The output first reaches
0.5 V at about 123.45 µs. The input reaches that threshold at 50 µs, when
the output reads about 107 mV. The measured propagation delay is 73.44 µs.

```sh
cargo run --locked --quiet --bin spicecraft -- spice-core/examples/rc_crossings.cir
```

## Measure a waveform

The [ramp example](spice-core/examples/ramp_measurements.cir) keeps the last
0.8 ms of a 1 ms transient. It reports the average and RMS voltage between
two nodes, a signed sample at 375 µs and a voltage integral.

```sh
cargo run --locked --quiet --bin spicecraft -- spice-core/examples/ramp_measurements.cir
```

The full average is 1.2 V. Adding `FROM=375u TO=750u` to the average
measurement gives 1.125 V. Reversing the terminals for the sample gives −0.75 V.
Use `.MEAS TRAN mean AVG V(a,b)` for a time-weighted average or
`.MEAS AC peak MAX V(out)` for the largest recorded AC magnitude. For a
harmonic report, pair a transient analysis with `.FOUR 1k V(out)`.
The [current sensor example](spice-core/examples/sensor_charge.cir) uses
`.MEAS TRAN charge_c INTEG I(Vsense)` to measure 1 µC delivered to a load.
See the [report syntax and limits](ANALYSES.md#netlist-reports).

## Measure a sweep

The [RC cutoff example](spice-core/examples/rc_cutoff.cir) finds the frequency
where a 1 V AC input produces half the low-frequency output power. The
[DC threshold example](spice-core/examples/dc_threshold.cir) finds the base
voltage where a transistor pulls its collector down to half the supply.

```sh
cargo run --locked --quiet --bin spicecraft -- spice-core/examples/rc_cutoff.cir
cargo run --locked --quiet --bin spicecraft -- spice-core/examples/dc_threshold.cir
```

The cutoff is about 1,591.55 Hz and the phase there is −0.7854 radians.
The transistor reaches 2.5 V at its collector with 0.71954 V at its base.
Each report interpolates between the recorded samples.

The [RL impedance example](spice-core/examples/rl_impedance.cir) divides the
input magnitude by `IM(L1)`. With 1 V across 100 Ω and 10 mH in series at
1 kHz, the current is 8.467 mA and the impedance magnitude is 118.101 Ω.

Use [`.MEAS PARAM`](ANALYSES.md#calculations-from-measurements) to calculate
new values from earlier results. The [RLC example](spice-core/examples/rlc_bandwidth.cir)
finds half-power frequencies of 4,299.67 and 5,891.22 Hz. It subtracts them
for the bandwidth and calculates a quality factor of 3.16228.

```sh
cargo run --locked --quiet --bin spicecraft -- spice-core/examples/rlc_bandwidth.cir
```

## Run the Rust examples

```sh
cargo run --locked -p spice-core --example dc_operating_point
cargo run --locked -p spice-core --example diode_temperature
cargo run --locked -p spice-core --example ac_response
cargo run --locked -p spice-core --example transient_step
cargo test --locked --workspace
```

The DC example simulates a resistive divider and reports `v(out): 5.000000 V`. The examples are
under [spice-core/examples](spice-core/examples).

The diode example drives a silicon diode through 1 kΩ from 5 V. It prints 0.692888 V at
27 °C, 0.645052 V at 56 °C and 0.596611 V at 85 °C. A final nominal solve gives 0.692888 V
again. See [analysis behavior and limits](ANALYSES.md) for the model assumptions, numerical
checks and API changes. The [ngspice reference checks](NGSPICE.md) compare selected
circuits against an independent simulator.

## Running DC analyses from a netlist

Pass a deck to `SimulationSession::from_netlist` and run `AnalysisRequest::Infer`. This example
requests the small-signal gain and resistances at the DC operating point.

```spice
.TITLE Resistive divider
V1 in 0 9
R1 in out 1k
R2 out 0 2k
.TF V(out) V1
.END
```

The gain is 2/3, the input resistance is 3 kΩ and the output resistance is about 667 Ω.

For current gain, place a zero-volt source in series with the load and use
`.TF I(Vsense) Vin`. The [feedback example](spice-core/examples/current_transfer.cir)
gives 0.8 mA/V into the load and 2.5 kΩ at the sense port.

Replace the `.TF` line with `.DC V1 0 1 0.3` to sample 0, 0.3, 0.6 and 0.9 V. Use a negative
increment for a descending sweep. To vary the top resistor, use `.DC R1 1k 3k 1k`.
The output falls from 6 V to 4.5 V to 3.6 V. On the
[diode deck](spice-core/examples/diode_temperature.cir), replace the temperature
step with `.DC TEMP -40 85 25` to sweep the operating temperature in degrees Celsius.
Each sweep restores the original circuit.

Add a second range to repeat a sweep under several operating conditions. The
[BJT output curves](spice-core/examples/bjt_curves.cir) example uses
`.DC Vce 0 5 0.1 Ib 10u 30u 10u` to generate 51 collector voltages at each of
three base currents. At 5 V the `ic_ma` column reads 1.086, 2.171 and 3.255.
A current-controlled voltage source converts each milliampere to one volt.

```sh
cargo run --locked --quiet --bin spicecraft -- spice-core/examples/bjt_curves.cir > curves.csv
```

### The first line

ngspice always takes the first line of a deck as the title. SPICECraft also accepts a
card there, such as `V1 in 0 9`. A title can look like a card: `Resistor in series 5`
reads as 5 Ω between `in` and `series`.

- Start a title with `.TITLE` or `*`. Then it is never a card.
- Strict mode refuses a first line that could be either. It accepts a source or passive
  part with a value if one node is ground, or if its name has a number and another card
  uses one of its nodes. It also accepts a diode, transistor or switch with a declared
  model, a call of a defined subcircuit, and a `K` card for two coils of the deck. A
  title that is no possible card is an error too.
- The default mode guesses. It takes an unknown word or a missing or impossible value as
  a title. A diode, transistor or switch is also a title if its name has no number, none
  of its nodes is ground and its model is neither declared nor a type name such as `NPN`.
  It warns about such a title only if a number follows a letter in the first word.
  `Resistor in series 5` adds a resistor. A line with too few words is a title too, even
  if it names a model or ground. After its name, a diode needs two nodes and a model, a
  BJT three nodes and a model, a MOSFET four nodes and a model, a JFET three nodes and a
  switch three words. `S1 in out SX` with a declared model `SX` is a switch that is always
  closed. Other lines with a missing switch control, unclear nodes or grouped nodes, such as
  `S1 (in,out) (c,0) SX`, are an error or a title. Write a
  title with `.TITLE` above the card to avoid the guess.
- Transmission lines (`T` and `O` cards) are not supported. The default mode reads the
  first line as one, and reports an error, in three cases: its second and fourth nodes are
  ground, a `T` card sets `Z0` or `TD` or an `O` card sets `LEN`, or only unsigned values
  follow the four nodes and there are at least two. Otherwise the line is a title.

Start a continuation line with `+` to split a long model, source or directive.
For example, the [turn-off deck](spice-core/examples/bjt_turnoff.cir) uses
a parameter to set the end of the falling edge.

```spice
.PARAM drive=1u fall=10n
Ib 0 base PWL(0 {drive} 100n {drive}
+             {100n + fall} 0 4u 0)
```

Real DC matrix solves check the residual of each stamped equation. If factorization produces
a finite solution that fails this check, the kernel can retry with exact power-of-two row
scaling. A solution must pass against the original equations, apart from
[rounding noise](ANALYSES.md#residual-checks). A large residual identifies the failing
equation in the solver error.

## Node names

In a netlist, `input` and `INPUT` connect to the same electrical node.
SPICECraft ignores ASCII letter case when assembling and looking up these
nodes. The first terminal spelling is retained for display. `GND`, in any case,
is a second name of node 0. A subcircuit pin called `gnd` is an ordinary pin.
Strict import refuses a call that does not tie it to ground, because ngspice
connects it to node 0. These rules apply to circuits built from parsed
documents as well as sessions loaded from text. Callers that construct a circuit
with `Circuit::new` or a table with `NodeTable::new` keep exact, case-sensitive
names.

## Subcircuits

Use `Xname pin1 pin2 definition` to instantiate a `.SUBCKT` definition. The pins bind in the
order declared by the definition. Instances can call other definitions, and the kernel prefixes
local device and node names with the instance path, such as `X1.Xfilter.mid`. Ground stays
shared across instances. The legacy top-level definition-first form creates scoped nodes for
its formal pins.

Definitions can declare [parameters](ANALYSES.md#subcircuit-parameters) with defaults,
as in `.SUBCKT cell p n PARAMS: r=1k`, and a call can replace them with `X1 a b cell r=2k`.

A [local model](ANALYSES.md#subcircuit-model-scope) belongs to the definition
that declares it. Different cells can use the same model name with different
parameters. A separately defined child uses its own declarations and global
models. The [temperature example](spice-core/tests/dialect/v1/local-shadow.cir)
shows all three lookups in one circuit.

Behavioral sources can use constants, `.PARAM` values, and affine voltage and current
references in DC operating points, source sweeps and transient analysis. For example, `BGAIN out 0 V={2*V(in)}`
drives `out` to twice the voltage at `in`. `V(a,b)` is the voltage at `a` minus the voltage
at `b`. `I(source)` uses the signed branch current of an independent voltage source,
inductor, or behavioral voltage source. Scalar behavioral voltages keep their
1 µΩ series resistance and expose the signed current in DC and transient
analysis, and in AC for time-independent expressions. Subcircuits bind these references
to their instance-local nodes and branches. Expressions with products of two circuit-dependent
terms, such as `V(in)*V(in)`, report an error. In a transient analysis `TIME` is the
trial time in seconds. A gain like `B1 out 0 V={(1+TIME)*V(in)}` uses the current
sample of `V(in)`. In AC analysis, a time-independent affine expression contributes its gains to
the complex equations. The DC offset affects bias only. A gain that changes with
`TIME` has no stationary AC response and raises an error.

E, F, G and H sources also accept the [linear `POLY(n)` form](ANALYSES.md#polyn-sources) found in
many operational amplifier macromodels.

For long transients, Rust clients can [visit accepted samples](ANALYSES.md#incremental-transient-results)
in time order. A callback can record one voltage or current, update a running
measurement or stop on the first threshold crossing.

## Frequency and time grids

For a low-pass filter, `.AC DEC 10 10 1k` gives 21 frequencies, including 10 Hz
and 1 kHz. `.AC OCT` uses the same convention per octave. `.AC LIN` takes a total count.

```spice
.TITLE RC low-pass filter
V1 in 0 DC 1 AC 1
R1 in out 1k
C1 out 0 1u
.AC DEC 10 10 1k
.END
```

Replace the AC directive with `.TRAN 1u 5m` to start at the initial operating
point. The capacitor stays at 1 V. Use `.TRAN 1u 5m UIC` to charge it from
zero, reaching about 0.6321 V after 1 ms. For a precharged capacitor, add
`IC=3` after `1u` on the C1 line and keep `UIC`. The voltage now falls from
3 V toward 1 V.

To initialize a node while the rest of the circuit settles, keep the original
C1 line and use `.IC V(out)=3` with `.TRAN 1u 5m`. The solver holds `out` at
3 V for the initial bias and releases it on the first step. The same deck's
`.OP` result remains 1 V. See [initial conditions](ANALYSES.md#initial-conditions)
for floating capacitors, device overrides and junction storage.

The [stored energy example](spice-core/examples/initial_energy.cir) uses
`IC=` to set a capacitor voltage and an inductor current. Both circuits have
a 1 ms time constant. After 1 ms their voltages have decayed from +3 V and
−2 V to about +1.104 V and −0.736 V.

```sh
cargo run --locked --quiet --bin spicecraft -- spice-core/examples/initial_energy.cir
```

Transient analysis adapts the initial 1 µs step and returns the actual sample
times. Use `.TRAN 1u 5m 2m 10u UIC` to retain only 2–5 ms of the charging
curve and cap steps at 10 µs throughout the simulation. The default
trapezoidal method starts with one backward Euler step. To use Gear
from Rust, call `TransientAnalysis::new(5e-3, 1e-6).with_method(IntegrationMethod::Gear)`
with `spice_core::analysis::TransientAnalysis` and `spice_core::solver::IntegrationMethod`.

## DC parameter sweeps

Use a global `.PARAM` and a `.STEP PARAM` directive with a range or a list.
`SimulationSession::from_netlist` retains the operands, and `AnalysisRequest::Infer` runs the
parameter sweep when the deck specifies DC operating-point analysis. Each sample assembles a
scratch circuit. The session keeps its original circuit and nominal parameters.

```spice
.PARAM RVAL=1k
V1 in 0 10
RUP in out {RVAL}
RDOWN out 0 1k
.STEP PARAM RVAL 1k 3.5k 1k
```

The example samples 1, 2, and 3 kΩ. An increment sweep includes the stop only when it lies
on the authored decimal grid. The kernel rejects grids above 1,000,000 samples and grids
whose samples cannot advance at floating-point precision.

For an ordered sweep, replace the last line with `.STEP PARAM RVAL LIST 2k 470 1k 2k`.
The solver visits every listed value in order, including the second 2 kΩ trial.
A list accepts 1 to 1,000,000 finite decimal literals with optional SPICE suffixes.

Rust callers can use
`parser::parse_prepared_netlist` with `ParamSweepAnalysis::sweep_prepared` for a fixed count
or `ParamSweepAnalysis::sweep_step` with `ParameterStep::from_literals` for an explicit
increment. Use `ParameterStep::from_list("RVAL", &[2000., 470., 1000., 2000.])`
with `sweep_step` to specify an ordered list. For a list, `start()` and `stop()` give
the first and last entries, `increment()` returns zero and `list_values()` returns the samples.

A step can drive several values through a chain of global parameters. Declare each
parameter once, after its dependencies. Stepping a derived parameter overrides its
formula for that trial and recomputes the parameters that depend on it. In the
[gain example](spice-core/examples/parameter_gain.cir), changing `trim` from 1 to 3
raises the current from 1 to 3 mA and the temperature from 27 to 47 °C. The
temperature-dependent load and amplifier produce 2, 6.12 and 12.48 V.

Supported operands include R/C/L values, inline resistor temperature coefficients,
DC voltage and current supplies, E/G/F/H gains, behavioral `V=` and `I=` expressions
and the ambient `.TEMP`. A sweep can also change values inside a named resistor,
diode, BJT, JFET or Level 1 MOSFET model. A MOSFET instance can vary `W`, `L`, `M`,
`AD`, `AS`, `PD` and `PS`. A JFET instance can vary `AREA` and `M`. See the
[parallel MOSFET sweep](spice-core/examples/mosfet_parallel.cir). Each nonlinear
trial solves a fresh DC operating point. Changes that affect only
[junction capacitance](ANALYSES.md#mosfet-body-junctions) leave that point unchanged.

In the [diode area sweep](spice-core/examples/diode_area.cir), increasing the number
of parallel cells from 1 to 8 increases saturation current and reduces series
resistance. At 1 mA the forward voltage falls from 675.118 to 603.834 mV. Repeating
the first trial gives the original voltage.

Prepared parameter sweeps require flat circuits with declared device models.
Subcircuits, mixed source waveforms, unsupported instance options and unused sweep
targets produce an error. A trial with invalid geometry, temperature or model
values aborts the sweep and leaves the nominal circuit intact.

See [CONTRIBUTING.md](CONTRIBUTING.md) for the issue and verification workflow, and
[ATTRIBUTION.md](ATTRIBUTION.md) for the kernel's source and licence.
