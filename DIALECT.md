# SPICECraft strict dialect profile v1

Use this matrix to check a self-contained discrete analog deck before
migration. It covers the strict parser, one inferred analysis and CSV
output. Each link opens an executable input. The profile version identifies
the cases and their expected behavior, independent of the crate version.

**Supported** means the named operation passes the listed check.
**Partial** means one form works and a related form fails during strict
import. **Rejected** means strict import must identify the offending card
and the CLI must emit no CSV. Unlisted forms are unqualified.

| Construct | Status | Runs | Refused | Evidence |
| --- | --- | --- | --- | --- |
| Operating point and `.END` | Supported | [divider](spice-core/tests/dialect/v1/divider.cir) | — | `Tap` and `tap` share a node. The 6 V divider gives 4 V and ignores a resistor after `.END`. |
| Global scalar expressions | Supported | [expressions](spice-core/tests/dialect/v1/expressions.cir) | — | A derived `.PARAM` and braced arithmetic give 1.5 mA through 3 kΩ, or 4.5 V. |
| First line and byte order mark | Partial | [byte-order-mark](spice-core/tests/dialect/v1/byte-order-mark.cir) | [title-line](spice-core/tests/dialect/v1/title-line.cir) | A mark before `V1 in 0 9` does not hide the source, so the divider gives 6 V. `Resistor in series 5` could be a title or a part, and fails. |
| Comments with `$` and `//` | Supported | [comment-dollar](spice-core/tests/dialect/v1/comment-dollar.cir) | — | Both start a comment after a space. In `net$1` the sign belongs to the name, and 3 V divide to 2 V there. |
| Powers | Partial | [powers](spice-core/tests/dialect/v1/powers.cir) | [power-chain](spice-core/tests/dialect/v1/power-chain.cir) | `-x^2` means `-(x^2)`, so 25 V − 3² V leaves 16 V. ngspice reads `2^3^2` as 64 and other tools as 512, so it needs parentheses. |
| `PWL` points | Partial | [pwl-order](spice-core/tests/dialect/v1/pwl-order.cir) | [pwl-disorder](spice-core/tests/dialect/v1/pwl-disorder.cir) | A ramp from 2 V to 4 V crosses 3 V at time 0, so the divider gives 1.5 V. Two points at 1 µs are a jump. A time before the one it follows fails, because ngspice keeps the order of the card. |
| Number suffixes | Partial | [suffix-mil](spice-core/tests/dialect/v1/suffix-mil.cir) | [suffix-atto](spice-core/tests/dialect/v1/suffix-atto.cir) | `W={2mil} L=25.4u` gives a ratio of two and 1 mA at 1 V overdrive. The suffix `a` fails, because `5A` is 5 aA in ngspice. |
| Ground name | Partial | [ground-name](spice-core/tests/dialect/v1/ground-name.cir) | [ground-pin](spice-core/tests/dialect/v1/ground-pin.cir) | `GND` in any case is node 0, also inside a definition, so 12 V across 10 kΩ and 10 kΩ gives 6 V. A pin named `gnd` must be tied to ground in every call. |
| Hierarchy | Supported | [hierarchy](spice-core/tests/dialect/v1/hierarchy.cir) | — | A global resistor model gives 4 V at `Xload.Xcell.Tap` through two calls. |
| Local declarations | Supported | [local-model](spice-core/tests/dialect/v1/local-model.cir) | — | The original divider with its resistor model inside the definition gives 4 V at `Xload.Tap`. |
| Local model shadowing | Partial | [local-shadow](spice-core/tests/dialect/v1/local-shadow.cir) | [local-wrong-type](spice-core/tests/dialect/v1/local-wrong-type.cir) | At 127 °C the caller, child and sibling use distinct values of `TC1` and give 3, 2 and 4 V. A local resistor model hides a global diode of the same name, so the diode reference fails. |
| Negative resistance | Supported | [negative-resistor](spice-core/tests/dialect/v1/negative-resistor.cir) | — | A 1 V source drives 1 kΩ and −3 kΩ in series. The divider gives `−3 / (1 − 3)`, or 1.5 V. |
| Forward diode | Supported | [diode](spice-core/tests/dialect/v1/diode.cir) | — | At 27 °C, 1 mA with `IS=1p N=1` gives 0.536006 V from the Shockley equation. |
| Reverse clamp | Supported | [breakdown](spice-core/tests/dialect/v1/breakdown.cir) | — | The original 10 V clamp gives 5.041413 V. Solving `V = 5 + VT × ln((10 − V) / 1 V)` neglects less than 5 nV from leakage and the 1 pS shunt. |
| Nominal breakdown and temperature coefficient | Partial | [breakdown-nominal](spice-core/tests/dialect/v1/breakdown-nominal.cir) | [breakdown-tcv](spice-core/tests/dialect/v1/breakdown-tcv.cir) | With a 6 V source and 1 kΩ load, `BV=5 IBV=1m` gives approximately 5 V across the diode. Strict import rejects `TCV` on the continuation line. |
| Bipolar knee current and base leakage | Partial | [bjt-knee](spice-core/tests/dialect/v1/bjt-knee.cir) | [bjt-resistance](spice-core/tests/dialect/v1/bjt-resistance.cir) | With `Vbc=0` and `If = 2 IKF` the base charge is 2, so 1 mA reaches the collector. Leakage of `ISE × (1e6 − 1)` raises the base current from 20 µA to 100 µA at `VT × ln(1e12)`, or 0.714674 V. Strict import rejects `RB` on the continuation line. |
| NMOS model levels | Partial | [mos1](spice-core/tests/dialect/v1/mos1.cir) | [mos3](spice-core/tests/dialect/v1/mos3.cir) | At level 1, unit width-to-length ratio and 1 V overdrive give 1 mA in saturation, so the drain sits at 4 V. Level 3 fails. |
| MOSFET instance options | Partial | [mos-geometry](spice-core/tests/dialect/v1/mos-geometry.cir) | [mos-option](spice-core/tests/dialect/v1/mos-option.cir) | `W=20u L=10u M=2` multiplies the 0.5 mA of a unit device by four, so 1 kΩ drops 2 V. `AD`, `AS`, `PD` and `PS` are accepted too. `TEMP` and every other word fail. |
| MOSFET threshold sign | Partial | [mos-pmos](spice-core/tests/dialect/v1/mos-pmos.cir) | [mos-depletion](spice-core/tests/dialect/v1/mos-depletion.cir) | A PMOS with `VTO=-1` and 1 V overdrive gives 1 mA. Depletion devices, an NMOS with a negative or a PMOS with a positive `VTO`, fail. |
| Switch hold band and initial state | Partial | [switch-band](spice-core/tests/dialect/v1/switch-band.cir) | [switch-initial](spice-core/tests/dialect/v1/switch-initial.cir) | With `VT=1 VH=.25`, a control falling from 2 V keeps 1 kΩ on through 1 V and opens at 0.5 V, so a 1 kΩ feed from 1 V reads 0.5 V and then 0.999001 V. `IC=` on a switch fails. |
| Switch resistances | Partial | [switch-resistance](spice-core/tests/dialect/v1/switch-resistance.cir) | [switch-reversed](spice-core/tests/dialect/v1/switch-reversed.cir) | With `RON=1k ROFF=3k` behind 1 kΩ, 4 V gives 3 V open and 2 V closed. `RON` of zero or less and `ROFF` below `RON` fail. |
| Switches in subcircuits | Supported | [subcircuit-switch](spice-core/tests/dialect/v1/subcircuit-switch.cir) | — | Two calls share local `SW` and `CSW` models. A closed 1 kΩ switch and a 500 Ω current switch divide 4 V to 1 V. With the first one open the other cell gives 1.333333 V. |
| Coupled inductors | Partial | [coupled-coils](spice-core/tests/dialect/v1/coupled-coils.cir) | [coupled-impossible](spice-core/tests/dialect/v1/coupled-impossible.cir) | 1 A at 1 kHz into one of three 1 mH coils gives `2π f L`, or 6.283185 V. The coefficients 0.9 and 0.7 give 0.9 and 0.7 of it at the other two. The set 0.9, 0.9 and −0.9 is valid in pairs, but no three coils can have it, so it fails. |
| Polynomial controlled sources | Partial | [polynomial](spice-core/tests/dialect/v1/polynomial.cir) | [polynomial-square](spice-core/tests/dialect/v1/polynomial-square.cir) | `E1 e 0 POLY(2) a 0 b 0 1 10 -5` adds 1 V, ten times 2 V and minus five times 3 V, or 6 V. An `F` source with 1 mA offset and gain 2 gives 5 V. A nonzero quadratic coefficient fails. |
| Subcircuit parameters | Partial | [subcircuit-parameters](spice-core/tests/dialect/v1/subcircuit-parameters.cir) | [subcircuit-multiplier](spice-core/tests/dialect/v1/subcircuit-multiplier.cir) | Two calls of one divider use 1 kΩ and 3 kΩ over a local `.PARAM` of 1 kΩ, so 4 V gives 2 V and 1 V. `M=2` on a call fails unless the definition declares `M`. |
| Grouped nodes | Partial | [grouped-nodes](spice-core/tests/dialect/v1/grouped-nodes.cir) | [grouped-name](spice-core/tests/dialect/v1/grouped-name.cir) | `R1 (a o) 1k` and `R2 o,net(1) 1k` connect as in ngspice, so 3 V gives 2 V and 1 V. `net(1)` stays one name. `net(a,1)`, unbalanced parentheses and a grouped card on the first line fail. |
| Linear AC sweep | Supported | [lowpass](spice-core/tests/dialect/v1/lowpass.cir) | — | Check magnitude in volts and phase in degrees against `2 / (1 + j 2π f RC)` at 100 and 200 Hz. |
| Capacitor startup | Supported | [charge](spice-core/tests/dialect/v1/charge.cir) | — | `.IC` with `.TRAN ... UIC` starts at 1.5 V. Adding `I Δt / C` yields 2 V at 1 µs. |
| Descending DC sweep and CSV | Supported | [resistance](spice-core/tests/dialect/v1/resistance.cir) | — | Check ordered 2 kΩ and 1 kΩ rows, 1 V and 1.5 V outputs and the quoted axis `"Resistance (Rtrim, ohm)"`. |
| External deck | Rejected | — | [include](spice-core/tests/dialect/v1/include.cir) | `.include missing.lib` fails at the file directive. |
| Library section | Rejected | — | [library](spice-core/tests/dialect/v1/library.cir) | `.lib missing.lib tt` fails at the library directive. |
| Command block | Rejected | — | [control](spice-core/tests/dialect/v1/control.cir) | `.control` fails before any command executes. |
| Transmission line | Rejected | — | [transmission-line](spice-core/tests/dialect/v1/transmission-line.cir) | `T1 a 0 b 0 50 1n` fails at the card. The device model does not connect the two ends yet. |
| Lossy transmission line | Rejected | — | [lossy-line](spice-core/tests/dialect/v1/lossy-line.cir) | `O1` with inline `R`, `L`, `C` and `LEN` fails at the card for the same reason. |
| Exponential and modulated waveforms | Rejected | — | [waveform-exp](spice-core/tests/dialect/v1/waveform-exp.cir) | `EXP` fails by name, and so do `SFFM` and `AM`. Use `SIN`, `PULSE` or `PWL`. |
| Comma in a number | Rejected | — | [number-comma](spice-core/tests/dialect/v1/number-comma.cir) | `1,000` as a resistance fails on the continuation line that contains it. |
| Table function | Rejected | — | [table-function](spice-core/tests/dialect/v1/table-function.cir) | `table(V(s),0,0,1,10)` in a `B` source fails at the card, also in a definition that no call uses. |
| Second analysis | Partial | [step-op](spice-core/tests/dialect/v1/step-op.cir) | [analysis-second](spice-core/tests/dialect/v1/analysis-second.cir) | `.STEP` with `.OP` divides 6 V to 3 V and 2 V. `.TRAN` beside `.OP` fails, because only the first would run. |
| Global nodes | Rejected | — | [global-node](spice-core/tests/dialect/v1/global-node.cir) | `.global vdd` fails, since a definition would use its own `vdd`. |
| Conditional cards | Rejected | — | [conditional](spice-core/tests/dialect/v1/conditional.cir) | `.if` fails before either branch can supply a load. |

Earlier revisions of this unreleased profile rejected `BV`. The
[breakdown model](ANALYSES.md#reverse-diode-breakdown) now accepts
`BV` with optional `IBV` and `NBV` on standalone diodes.

Every case runs without supplied files, so `.include` stays in the rejected
rows. With `--include NAME=FILE` the same checks apply to a deck split over
several texts. See [supplied includes](ANALYSES.md#supplied-includes) and
the [equivalence and refusal tests](spice-core/tests/strict_includes.rs).

## Reproduce the checks

Run the [matrix test](spice-core/tests/dialect_matrix.rs) from the repository
root or inspect one case with the CLI.

```sh
cargo test --locked -p spice-core --test dialect_matrix -- --nocapture
cargo run --locked --quiet --bin spicecraft -- --strict spice-core/tests/dialect/v1/lowpass.cir
```

The test reads this table and runs each deck through
`SimulationSession::from_netlist_strict` and `spicecraft --strict`. It
reports imported decks, completed analyses, agreement with analytical
expectations and expected refusals separately. These cases use hand-derived
targets. See the [ngspice comparisons](NGSPICE.md) for external simulator
evidence and the [analysis guide](ANALYSES.md) for wider model limits.

## Case format

Keep each input in [the v1 directory](spice-core/tests/dialect/v1) and link
its file stem exactly once in the table. The test checks both columns for
partial support. Use one of these annotations on comment lines after the
deck, keeping each file runnable as ordinary SPICE input.

- `* CSV ` precedes the exact header and each expected numeric row. The
  runner compares every finite value within `1e-12 + 1e-8 × abs(expected)`
  in the displayed units, allowing for rounding and 1 pS node shunts.
  It checks the CLI and library output byte for byte.
- `* REJECT 3 external disabled .include missing.lib` requires a strict
  parse error naming the file, physical line 3 and all four tokens.
  The CLI must exit with code 1 and leave standard output empty.
