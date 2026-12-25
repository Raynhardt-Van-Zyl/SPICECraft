# SPICECraft analysis behavior and limits

The kernel is pre-alpha. The checks below exercise specific models and operating ranges.
They do not establish compatibility with every SPICE dialect or process model.

## Contents

- [Input](#input)
  - [Strict input](#strict-input)
    - [Supplied includes](#supplied-includes)
  - [Cards, comments and node lists](#cards-comments-and-node-lists)
  - [Numbers and expressions](#numbers-and-expressions)
  - [Subcircuit parameters](#subcircuit-parameters)
  - [Subcircuit model scope](#subcircuit-model-scope)
- [Sources](#sources)
  - [Source waveforms](#source-waveforms)
  - [Controlled sources](#controlled-sources)
  - [`POLY(n)` sources](#polyn-sources)
  - [Behavioral sources](#behavioral-sources)
- [Device models](#device-models)
  - [Default values](#default-values)
    - [Resistors](#resistors)
    - [Diodes](#diodes)
    - [Bipolar transistors (`NPN`, `PNP`)](#bipolar-transistors-npn-pnp)
    - [MOSFETs, level 1 (`NMOS`, `PMOS`)](#mosfets-level-1-nmos-pmos)
    - [Junction field-effect transistors (`NJF`, `PJF`)](#junction-field-effect-transistors-njf-pjf)
    - [Switches (`SW`, `CSW`)](#switches-sw-csw)
  - [Resistor temperature coefficients](#resistor-temperature-coefficients)
  - [Negative resistors](#negative-resistors)
  - [Mutual inductance](#mutual-inductance)
  - [Diode charge and reverse recovery](#diode-charge-and-reverse-recovery)
  - [Reverse diode breakdown](#reverse-diode-breakdown)
  - [Bipolar junction capacitance and transit times](#bipolar-junction-capacitance-and-transit-times)
  - [Bipolar Early effect](#bipolar-early-effect)
  - [Bipolar knee currents and base leakage](#bipolar-knee-currents-and-base-leakage)
  - [MOSFET geometry](#mosfet-geometry)
  - [MOSFET threshold](#mosfet-threshold)
  - [MOSFET gate overlap](#mosfet-gate-overlap)
  - [MOSFET body junctions](#mosfet-body-junctions)
    - [Body diode current](#body-diode-current)
  - [Junction field-effect transistors](#junction-field-effect-transistors)
  - [Switches](#switches)
    - [Switch hysteresis](#switch-hysteresis)
  - [Semiconductor temperatures](#semiconductor-temperatures)
- [Analyses](#analyses)
  - [DC operating point and sweeps](#dc-operating-point-and-sweeps)
  - [DC transfer function](#dc-transfer-function)
  - [DC sensitivity](#dc-sensitivity)
  - [Temperature](#temperature)
  - [Parameter sweeps with `.STEP PARAM`](#parameter-sweeps-with-step-param)
  - [Seeded Monte Carlo](#seeded-monte-carlo)
  - [Worst case](#worst-case)
  - [AC and noise](#ac-and-noise)
  - [Poles and zeros](#poles-and-zeros)
  - [Single-tone distortion](#single-tone-distortion)
  - [Transient and spectral analyses](#transient-and-spectral-analyses)
    - [Transient step control](#transient-step-control)
    - [Initial conditions](#initial-conditions)
    - [Fourier reports](#fourier-reports)
- [Output](#output)
  - [Netlist reports](#netlist-reports)
    - [Averages and RMS values](#averages-and-rms-values)
    - [Signed DC and transient currents](#signed-dc-and-transient-currents)
    - [Measuring DC and AC sweeps](#measuring-dc-and-ac-sweeps)
    - [AC branch currents](#ac-branch-currents)
    - [Calculations from measurements](#calculations-from-measurements)
    - [Transient delays and Fourier reports](#transient-delays-and-fourier-reports)
  - [Selected AC columns](#selected-ac-columns)
  - [Selected transient columns](#selected-transient-columns)
  - [Transient step statistics](#transient-step-statistics)
  - [Result files](#result-files)
- [Numerical methods](#numerical-methods)
  - [Convergence limits](#convergence-limits)
  - [DC recovery searches](#dc-recovery-searches)
  - [Loops of voltage sources](#loops-of-voltage-sources)
  - [Residual checks](#residual-checks)
  - [Sparse DC experiment](#sparse-dc-experiment)
  - [Compiled AC sweeps](#compiled-ac-sweeps)
  - [Integration methods](#integration-methods)
  - [Steps for sine sources and ramps](#steps-for-sine-sources-and-ramps)
  - [Source corners](#source-corners)
  - [Switching instants](#switching-instants)
  - [Sweep workers](#sweep-workers)
- [Rust notes](#rust-notes)
  - [Incremental AC results](#incremental-ac-results)
  - [Incremental transient results](#incremental-transient-results)
  - [Parser and Rust API notes](#parser-and-rust-api-notes)

## Input

### Strict input

The CLI flag `--strict` and `SimulationSession::from_netlist_strict(text, source_name)`
use the same checks as `parser::parse_prepared_netlist_strict`. The label
`source_name` appears in diagnostics. Rust callers provide the input as a
string. The parser never opens the label or any referenced file.

```rust
use spice_core::{engine::{AnalysisRequest, SimulationSession}, parser::parse_prepared_netlist_strict};

fn main() -> spice_core::Result<()> {
    let deck = "V1 x 0 1\nR1 x y 1k\nR2 y 0 1k\n.op\n.end\nR3 y 0 1k";
    let prepared = parse_prepared_netlist_strict(deck, "divider.cir")?;
    let mut session = SimulationSession::from_prepared(prepared.without_source_text())?;
    let _result = session.run(AnalysisRequest::Infer)?;
    Ok(())
}
```

The example returns 0.5 V at `y`. Only the text through the first exact,
case-insensitive `.END` reaches preparation. `.ENDS` closes a subcircuit.
Comments and anything after the terminator cannot add components or
change earlier parameters. Strict checks run before returning a prepared
deck, so a refusal never reaches the CLI's CSV writer.

- Use an explicit `.TITLE` or a `*` comment for a title. Keep subcircuit
  definitions at top level and use `Xname pins... definition` for calls.
  Device names must be unique within each definition and at top level,
  ignoring case. Transmission lines (`T` and `O` cards) are unsupported.
  Strict import refuses every such card, and the default mode each one it uses.
- Supply model definitions at top level or inside a definition. Forward
  references work. Model names must be unique ignoring case within a scope. Diodes, BJTs, MOSFETs,
  JFETs and switches must name a compatible declaration. The parser checks
  the final model fields against the [implemented subset](spice-core/src/parser/parser/strict/model_fields.rs).
  For [diode breakdown](#reverse-diode-breakdown), `IBV` and `NBV` require `BV`.
- Library sections, conditional directives, `.CONTROL`, `.ENDC`, and
  unrecognized directives fail. So does an include, unless the caller
  [supplies its text](#supplied-includes). The supported print form is
  `.PRINT DISTO V(node)`.
- A second analysis card, such as `.TRAN` beside `.OP`, fails because only one
  analysis would run.
- Strict diagnostics identify the source and one-based physical line.
  Model errors inside devices identify the definition and, when reachable,
  a representative instance path. Solver and existing analysis diagnostics
  retain their own formats.

These checks cover input structure and model binding. Passing them does
not certify all device options or numerical accuracy. The compatibility
entry points skip unknown directives other than `.IF`, `.ELSEIF`, `.ELSE`, `.ENDIF` and
`.GLOBAL`. They allow generic models in some cases, ignore some model fields and read cards
after `.END` (one third of a volt at `y` above).
[`parser::netlist_warnings`](spice-core/tests/netlist_warnings.rs) lists every reason why
strict import refuses such a deck, and the command prints them as warnings. The list has one
entry per card, field or option, with its line. It leaves out a line
that the default mode and ngspice both read as the title, such as `VDD vdd 5` on line 1,
unless a number follows a letter in its first word. The list does not change a result. No
function that imports a deck prints or returns it by itself.
Neither mode loads external netlists.

#### Supplied includes

A deck can share `.MODEL` and `.SUBCKT` text through `.INC` or `.INCLUDE`
once the caller hands over every text by name. The parser still never opens
a file. In this example both the deck and `parts/clamp.inc` use an include.

```rust
use spice_core::{engine::SimulationSession, parser::IncludeSources};

fn main() -> spice_core::Result<()> {
    let mut parts = IncludeSources::new();
    parts.insert("parts/clamp.inc", ".inc diodes.inc\n.subckt clamp k\nD1 0 k Z\n.ends")?;
    parts.insert("parts/diodes.inc", ".model Z D(IS=1e-14 BV=5.1 IBV=1m)")?;
    let deck = "V1 in 0 10\nR1 in rail 1k\nX1 rail clamp\n.include parts/clamp.inc\n.op";
    let _session = SimulationSession::from_netlist_strict_with_includes(deck, "bench.cir", &parts)?;
    Ok(())
}
```

`parser::parse_prepared_netlist_strict_with_includes` returns the prepared
deck instead. On the command line, bind each name to a file with
`--strict --include NAME=FILE`. The first `=` ends the name, so a name that
contains one needs the Rust API. The [split clamp](spice-core/examples/includes/clamp.cir)
gives 5.140889 V, the same as one file with the parts pasted in.

- A name is a case-sensitive relative path with `/` separators. The deck
  sits at a virtual root and a reference starts from the directory of the
  source that contains it. `.` and `..` are resolved as text. A name that
  leaves the root, an absolute path, a backslash or a drive letter fails.
  Quote a name that contains spaces or a semicolon.
- Each card is replaced by its text at that position. The prepared deck is
  self-contained, so parameter and temperature trials work after
  `without_source_text()`. Supplied texts that no card names are ignored.
- A `+` line cannot continue a card across the start or end of an include.
  A `.SUBCKT` must close in the source that opened it, and `.END` belongs
  in the deck. An include inside a definition can supply local models.
- Include errors and strict checks name the source and its original line,
  followed by the chain of include cards, as in
  `parts/z.inc:4: … (included from bench.cir:3)`. A value that fails to
  parse usually keeps its existing message without a line.
- One deck can nest 16 levels, expand 1,024 include cards and add 1,000,000
  lines or 16 MiB of text, counting repeated texts each time. A cycle fails
  at the card that closes it.

`.LIB` sections, conditional cards and `.CONTROL` remain unsupported inside
supplied texts. The compatibility parser ignores includes.

### Cards, comments and node lists

[Continuation lines](spice-core/tests/parser_continuation.rs) begin with
`+` after optional whitespace. Blank lines and full-line comments may
intervene. A comment ends at its physical newline. A missing preceding
card or an empty continuation gives a parse error with the physical line
number. The parser leaves control commands separate. The document retains
the original physical lines with normalized line endings.

A full-line comment starts with `*`, `;`, `$` or `//`. Within a card `;` always starts a
comment. [`$` and `//`](spice-core/tests/integration_first_line.rs) need a space or a
comma before them, so `net$1` and `a//b` stay names. ngspice 44.2 agrees on `$`, but
ends a card at any `//`. One UTF-8 byte order mark at the start of a deck or a
supplied include text is ignored.

[Node lists](spice-core/tests/integration_node_fields.rs) may use parentheses and
commas, so `R1 (a o) 1k`, `R1 a,o 1k` and `R1 a o 1k` are the same card. This includes
control nodes and `.SUBCKT` ports, but not sense sources or the coils on a K card.
Balanced parentheses inside a name belong to it, as in `net(1)`. Unbalanced or nested
parentheses, `net(a,1)`, a device name such as `S1(a,o)` and a model joined to other text
are errors. So is such a card on the first line with text, which ngspice takes as the
title. Start any other title with `*` or `.TITLE`, or it can read as a card.

### Numbers and expressions

Numbers accept the suffixes `T`, `G`, `Meg`, `k`, `mil`, `m`, `u`, `n`, `p` and `f` in any
case. [`mil`](spice-core/tests/integration_number_suffixes.rs) is 25.4 µm. ngspice 44.2
reads it the same way on device and `.MODEL` cards, in B sources and in `VOL=`, `CUR=` and
`VALUE=` expressions. In the braces or quotes of other cards, on `.PARAM` cards, and for the parameters
of `.SUBCKT` and X cards it takes `2mil` as 2e-3. `10milliohm` is 254 µΩ in both.
Other letters after a number are a unit without effect, so `1kohm` is 1000. ngspice reads the
suffix `a` as 1e-18, so `5A` is not five ampere there. Strict import refuses it.
Compatibility import ignores it.

Use braces or single quotes around expressions that contain spaces.
The [analysis parser](spice-core/tests/parser_analysis_expressions.rs)
keeps grouped expressions intact in `.DC`, `.AC`, `.NOISE`, `.DISTO` and
`.TRAN` grid operands. Independent DC, AC and waveform values also allow
nested functions such as `{max(1u, period / 8)}`. These operands must
evaluate to finite constants using the netlist parameters.

Global parameter assignments, passive values and controlled-source gains
must be finite, complete expressions. A missing or malformed operand
reports its owner. Scaled literals such as `913u` round once, as `913e-6`.

Numeric `.MODEL` values may refer to global parameters, also on continuation
lines. A local model can also use the [parameters of its subcircuit](#subcircuit-parameters).
Invalid or non-finite values and values that depend on the solution report the
model and parameter name.

`^` raises to a power. A minus sign before it applies last, so `-x^2` is `-(x^2)`.
Some forms [depend on the simulator](spice-core/tests/integration_power_signs.rs), and
strict import asks for parentheses:

- `2*-x+1` gives `2*x-1` in ngspice parameters and `2*(-x)+1` in its B sources and in
  compatibility import. ngspice refuses `2*-x` alone. A minus before a name, brackets or a
  call needs parentheses there, as in `2*(-x)+1`. A number needs none, as in `2*-3+x`.
- `--x+1` gives `-x-1` in ngspice parameters and `x+1` in compatibility import. Two signs
  with a minus before an operand always need parentheses, as in `-(-x)+1`.
- `2^3^2` gives 64 in ngspice. Compatibility import reads `2^(3^2)`, or 512.
- `2*-3^2` gives 18 in ngspice parameters and −18 in its B sources. Compatibility import
  gives the same results. With a name, brackets or a call, as in `2*-x^2`, ngspice
  parameters give `2/x^2` and compatibility import still squares `-x`.
- `--2^2` gives −4 in ngspice parameters and 4 in compatibility import. `+-2^2` gives 4 in
  ngspice parameters and −4 in compatibility import.

On a B card, strict import accepts all these forms except the chain `2^3^2`.
A negative number to an odd whole power keeps its sign: `(-2)^3` is −8, but 8 in ngspice unless
its LTspice mode is on.

### Subcircuit parameters

A definition can have parameters with default values, and a call can
replace them:

```spice
.param load=1k
X1 in out divider PARAMS: top={2*load}
.subckt divider p n PARAMS: top=1k ratio=3
.param bottom={ratio*top}
R1 p n {top}
R2 n 0 {bottom}
.ends
```

`PARAMS:` is optional on both cards. The scope rules are:

- A call evaluates its values with the names of the caller. Here `top` is
  2 kΩ and `bottom` 6 kΩ.
- Defaults, `.PARAM` cards in the definition, local models and devices see
  the names of the definition first, then those of the caller, then the
  global ones. So a nested cell also sees the parameters of the cell that
  calls it.
- Local `.PARAM` cards may follow the devices that use them.

ngspice 44.2 follows the same rules with one exception. If the called definition
declares a name that a call value uses, ngspice takes the value of the called
definition. With `X2 p n cell r={2*w}` in a cell with `w=1k` and `.subckt cell p n r=5k w=6k`,
SPICECraft passes 2 kΩ and ngspice 12 kΩ. Use different names to get the same result.

Stricter than ngspice, a call can set only parameters of the `.SUBCKT` card.
Without a parameter `M`, a call with `M=2` therefore fails and does not
multiply the cell. A definition can declare a name only once. A default or
`.PARAM` that refers to a name declared later, or to itself, fails even if a
caller has that name. Every parameter needs a default.

Cards and local models that use a parameter are checked with the values of each call,
so their errors name the instance instead of the line, and a definition without calls
is not checked. In `SubcircuitSpec.models`, values that use a parameter are missing. The
[parameter tests](spice-core/tests/integration_subcircuit_parameters.rs)
cover these rules. Calls inside definitions can expand to at most 1,000,000 components.

### Subcircuit model scope

Each `.SUBCKT` can declare a local `.MODEL`. A device looks up the model
in its own definition, then at top level. The first match by name hides
any global declaration, even when the local model has the wrong type.
Local definitions stay private to the declaring subcircuit in both import
modes.

In [this example](spice-core/tests/dialect/v1/local-shadow.cir) three
1 mA sources each drive a 1 kΩ resistor named by model `RT`. At 127 °C,
100 °C above the reference temperature, the caller uses `TC1=.02`,
its separately defined child uses the global `TC1=.01`, and a sibling
uses `TC1=.03`. Their voltages are 3, 2 and 4 V respectively. The child
sees the same model no matter which definition calls it.

A local model may refer to a global scalar parameter declared later, and
to the [parameters](#subcircuit-parameters) of its own definition.
Keep the definitions themselves at top level. Physically nested
definitions and `.STEP PARAM` over hierarchical circuits remain
unsupported. A nested call between separate definitions is supported.

`S` and `W` switches follow the same scope, with `VH`, `IH` and the `ON` and
`OFF` flags. Each instance holds its own state. A nested `W` senses a voltage
source or an E, H or B voltage branch of its own definition, as F and H do.
[Tests](spice-core/tests/integration_subcircuit_switches.rs) compare nested
switches bit for bit with the flat circuit.

## Sources

A source needs a value, a waveform or an `AC` clause. An omitted `DC` value is the value of
the waveform at time zero, or 0 without a waveform. The `AC` phase is 0 if it is omitted. The
[README](README.md#source-forms) lists the forms. An empty cell in the last column means that
ngspice 44.2 has the same default.

| Field | SPICECraft | ngspice 44.2 |
| --- | --- | --- |
| `AC` without a magnitude | error | 1 |
| `SIN(VO VA FREQ TD THETA PHASE)`: first three values | required | `FREQ` is `1 / TSTOP` |
| `SIN`: `FREQ` of 0 | 0 Hz | `1 / TSTOP` |
| `SIN`: `TD`, `THETA`, `PHASE` | 0 s, 0 s⁻¹, 0° | |
| `PULSE(V1 V2 TD TR TF PW PER)`: first two values | required | |
| `PULSE`: `TD` | 0 s | |
| `PULSE`: `TR` omitted or 0 | jump without duration | `TSTEP` |
| `PULSE`: `TF` omitted | the value of `TR` | `TSTEP` |
| `PULSE`: `TF` of 0 | jump without duration | `TSTEP` |
| `PULSE`: `PW` omitted | the pulse does not end | `TSTOP` |
| `PULSE`: `PW` of 0 | no flat part | `TSTOP` |
| `PULSE`: `PER` omitted or 0 | one pulse | `TSTOP` |
| `PWL`: before the first and after the last point | the nearest value | |
| `PWL`: points out of order | sorted by time, refused in strict mode | used as written, with a warning |

`TSTEP` and `TSTOP` are the first two values on the `.TRAN` card. Its other defaults are in
[transient step control](#transient-step-control).

### Source waveforms

A [delayed sine source](spice-core/tests/integration_sine_bias.rs) holds
`offset + amplitude × sin(phase)` until its delay expires. The phase is
in degrees. Both damping and oscillation begin at that instant. For example,
`SIN(2 3 1k 100u 1k 30)` starts at 3.5 V and stays there through 100 µs.
The implicit DC value is the waveform value at zero. An explicit `DC`
overrides that value in operating-point analysis. A frequency of zero
means zero hertz in SPICECraft.

[Piecewise-linear inputs](spice-core/tests/integration_pwl.rs) use the left
value at repeated timestamps and the right value for the following segment.
After a jump the solver restarts with backward Euler and retains stored charge
and flux. For reactive circuits the controller limits a ramp's change per step
to `sqrt(reltol)` times the source range over the run, subject to the minimum
time step. This improves sampling of small ramps that fall below the ordinary
voltage tolerance.

Explicit DC and AC drives can coexist with SIN, PULSE or PWL waveforms. An explicit
DC value takes precedence over the waveform's implicit bias. The points of a `PWL`
waveform belong in the order of time. The default mode sorts them, ngspice keeps the
order of the card, and strict import refuses a time before the last. Malformed independent
sources propagate errors through top-level and subcircuit assembly.

### Controlled sources

[Nested E, G, F and H sources](spice-core/tests/integration_subcircuit_controlled.rs)
bind their terminals in the local instance. F and H can sense [local V, E, H
or voltage-output B branches](spice-core/tests/integration_subcircuit_branches.rs)
in either order. A B current output has no sense branch. AC requires a
time-independent B voltage expression.
[E sources](spice-core/tests/integration_vcvs.rs) impose ideal voltage
constraints with named branch currents. Conflicting constraints are errors.
F and H take positive current into the controlling source's positive
terminal.

### `POLY(n)` sources

[Linear `POLY(n)` forms](spice-core/tests/integration_polynomial_sources.rs) of
E, F, G and H sources add a constant and one gain per control, at the top level and
in subcircuits. `E1 out 0 POLY(2) a 0 b 0 1 10 -5` gives
`1 + 10 × V(a) − 5 × V(b)`. Missing gains are zero. Coefficients beyond the
linear terms must be zero and must not depend on a parameter. A single coefficient
with `POLY(1)` is an error, since SPICE2 reads it as the gain and ngspice as the
constant. Write arithmetic in braces. These sources are behavioral devices and share the limits of
[behavioral expressions](README.md#subcircuits), including the 1 µΩ output
resistance of E and H.

### Behavioral sources

A `B` source with `V=` or `I=` can use products, quotients, powers, functions and conditions of
node voltages, branch currents, parameters and `TIME`. A source that is linear in the circuit
quantities enters the equations directly. Any other source takes part in the Newton iteration with
its exact derivatives. The [DC tests](spice-core/tests/integration_nonlinear_sources.rs) and
[transient tests](spice-core/tests/integration_nonlinear_transient.rs) compare with closed forms.

| Form | Meaning |
| --- | --- |
| `+ - * / ^` | Usual order, and `-x^2` is `-(x^2)`. `**` is not accepted |
| `exp ln log log10 sqrt abs` | `log` is the natural logarithm, as in ngspice |
| `sin cos tan atan sinh cosh tanh` | Angles in radians |
| `min max` | Two arguments |
| `sgn(x)` | −1, 0 or 1. It is 0 at 0 |
| `limit(x,a,b)` | `x` between the two bounds, in either order |
| `> >= < <= == != <>` | 1 or 0. Write parentheses to compare the result again |
| `&& \|\| !` | 1 or 0. `&&` applies before `\|\|`, and `!` before a comparison |
| `c ? x : y`, `if(c,x,y)` | Only the selected branch is evaluated, so it can guard a quotient |
| `table(x, x1,y1, x2,y2, ...)` | Straight lines between the points. The first or the last value outside |
| `pwl(x, x1,y1, x2,y2, ...)` | The same between the points. The first and the last line go on outside |

Arithmetic, `if(c,x,y)`, `min`, `max` and the functions in the second and third rows also work in
`.PARAM` and in braces on other cards. Comparisons, `&&`, `||`, `!`, `c ? x : y`, `sgn`,
`limit`, `table` and `pwl` work in B sources and in
[`VALUE` and `TABLE` sources](#value-and-table-sources) only and are refused elsewhere. Some
functions differ between the modes of ngspice 44.2:

- `if()` exists only in its PSPICE mode (`set ngbehavior=psa`). `limit()` gives 0 without a message
  in its default mode. SPICECraft uses the PSPICE meaning of both. For a deck that must run in
  every mode, write `c ? x : y` and `min(max(x,a),b)`.
- `pwr`, `pwrs` and `atan2` of circuit quantities are refused by name, because ngspice changes
  the meaning with the mode or does not know the function. Unknown names
  such as `u`, `uramp`, `asinh` and `temper` are refused too.
- `table()` has the PSPICE meaning. ngspice knows it only after `VALUE` in its PSPICE mode and
  reads it as `pwl()` there, so the values outside the points differ.
- A negative base with a circuit quantity in the power needs an even whole exponent. ngspice
  gives 8 for `(-2)^3` in its default and PSPICE modes and −8 in others, such as the LTspice
  mode (`set ngbehavior=lt`). SPICECraft stops with an error instead of choosing a sign. Write
  `abs(x)^3` or `x*x*x`. The exponent 1 is an exception: `x^1` is `x`, as in the LTspice mode.

A trial of the iteration may leave the domain of a function, for example with `ln(V(a))` while
`V(a)` still starts at zero. The solver then moves the trial back. If the circuit rests at a point
without a value, as with `V={0.5*(V(o)+V(a)/V(o))}` at its own output `o`, the solver tries points
up to 1 V or 1 A beside it. If the solution itself has no value, the analysis stops and names the
source, the function and the argument. A solution where the slope is infinite, such as
`sqrt(V(a))` at 0 V, is accepted in DC and transient analysis. AC, noise, pole-zero, `.TF` and
`.SENS` refuse it.

An expression can have several solutions, or none. `V={V(o)>1 ? 0 : 2}` at its own output `o` has
none and ends in a convergence error. With several solutions the result depends on the start, and
another simulator may find another one. Each point of a `.DC` sweep starts these sources from
zero and not from the point before. A sweep of a comparator with hysteresis can therefore report
the unstable solution between its two states. A slow transient ramp with a capacitor at the output
follows the states, but the minimum step must be shorter than the time in which the output leaves
a state. The default minimum is `TSTEP / 1000`. If a run stops with an error at such a jump, lower
the minimum with `--tran-min-step`. With a ramp of 6 V/ms and `TSTEP` = 10 µs,
`V=limit(100*(V(a)+0.4*V(o)),-5,5)` behind 1 kΩ and 100 pF needs less than the default of 10 ns.
With `--tran-min-step 1e-14` its output changes near `V(a)` = 1.95 V and −1.95 V.

A source whose loop gain is exactly 1 when all voltages are zero, such as
`V=tanh(V(o))+V(a)` at its own output `o`, stops with `Singular matrix`, although it has a solution.

In a transient run with a capacitor or an inductor, the solver finds the time of each jump of a
condition or of `sgn`, as it does for [switches](#switch-hysteresis), and restarts the integration
there. A corner without a jump, as in `max(V(a),0)` or between two lines of a table, needs no
restart. Without storage a jump falls between two samples of the ordinary grid.

| Analysis | Nonlinear B source |
| --- | --- |
| `.OP`, `.DC`, `.TRAN`, `.STEP` | Supported |
| `.AC`, `.NOISE`, `.PZ`, `.TF`, `.SENS` | Exact slopes at the bias. The source adds no noise |
| `.DISTO` | Refused with the name of the source |

#### Tables

The points of `table()`, `pwl()` and a [`TABLE` source](#value-and-table-sources) obey the same
rules. The [table tests](spice-core/tests/integration_table_sources.rs) check them.

- Write at least two points, from the lowest to the highest input. Too few points, an odd number
  of values, an input below the one before it and a value that is not finite are errors. They name
  the value, and strict import names the file and the line.
- A coordinate is a number or an expression of parameters. It cannot change during a run.
- At a corner the slope of the line on the right counts. At the last point of `table()` and beyond
  it the slope is 0. This matters for `.AC`, `.NOISE`, `.PZ`, `.TF` and `.SENS` with a bias
  exactly at a corner.
  If rounding puts a bias just below its corner, the line on the left counts.
- Two points with the same input are a jump. The last value counts at and above this input. A
  transient run finds the time of the jump as for a condition. The first and the last line of
  `pwl()` cannot be a jump, because they give the slope outside.
- A table can have about 1,000 points, because an expression can have 4,096 parts.

[Behavioral sources](spice-core/tests/integration_behavioral_transient.rs)
can reference node voltages and branch currents during a trial, including feedback
and time-dependent gains. Voltage branches include independent sources, inductors
and behavioral voltage sources. A scalar behavioral voltage retains its 1 µΩ series resistance.
[Nonlinear expressions](#behavioral-sources) can also jump in the middle of a run.

### `VALUE` and `TABLE` sources

E and G sources accept the expressions of [behavioral sources](#behavioral-sources). They are the
same devices with the name of the card, so all statements about B sources hold for them too.

```spice
.param gain=2
Vin in 0 0.3
E1 sq 0 VALUE={gain*V(in)*V(in)}
E2 lim 0 TABLE {1000*V(in)} = (-5,-5) (5,5)
G1 0 out TABLE {V(in)} = (0,0) ({gain/4},1m)
+ (1,5m)
Rsq sq 0 1k
Rlim lim 0 1k
Rout out 0 1k
F1 0 sense E1 -1
Rsense sense 0 1k
.op
```

| Form | Meaning |
| --- | --- |
| `VALUE={expr}`, `VALUE {expr}`, `VALUE='expr'` | Voltage of an E source or current of a G source |
| `VOL=...` on E, `CUR=...` on G | The same, as in ngspice |
| `TABLE {expr} = (x1,y1) (x2,y2) ...` | [Table](#tables) of the expression. The `=` is optional |

Commas, spaces and parentheses can separate the values of a table, also over several lines. Put
the input and every coordinate with arithmetic in braces or quotes. The branch current `I(E1)`
is available to probes, expressions, F and H sources. Text after the expression, such as `m=2` or
`TC1=0.1`, is an error. `LAPLACE`, `FREQ` and the words `VCVS` and `VCCS` before `VALUE` are
refused. In a definition without a call these cards are not read.

## Device models

### Default values

These tables list the value that SPICECraft uses when a deck does not set a field. The
last column shows the default of ngspice 44.2 only where it is different. All values are
at 27 °C, the default operating temperature and the default `TNOM` in both programs. `.NOISE`
alone uses [300 K](#ac-and-noise) if the deck sets no temperature. The defaults of sources are
in [their own part](#sources).

#### Resistors

| Field | SPICECraft | ngspice 44.2 |
| --- | --- | --- |
| `TC1` or `TC`, `TC2` | 0 | |
| `TNOM` | 27 °C | |

A resistor model has no geometry fields (sheet resistance, `W`, `L`).
See [resistor temperature coefficients](#resistor-temperature-coefficients).

#### Diodes

| Field | SPICECraft | ngspice 44.2 |
| --- | --- | --- |
| `IS` | 1e-14 A | |
| `N` | 1 | |
| `RS` | 0 Ω | |
| `CJO`, `CJ0` or `CJ` | 0 F | |
| `VJ` or `PB` | 1 V | |
| `M` or `MJ` | 0.5 | |
| `FC` | 0.5 | |
| `TT` | 0 s | |
| `EG`, `XTI` | 1.11 eV, 3 | |
| `BV` | none, no breakdown | |
| `IBV` | 1 mA | |
| `NBV` | the value of `N` | |

See [reverse breakdown](#reverse-diode-breakdown),
[diode charge](#diode-charge-and-reverse-recovery) and
[semiconductor temperatures](#semiconductor-temperatures).

#### Bipolar transistors (`NPN`, `PNP`)

| Field | SPICECraft | ngspice 44.2 |
| --- | --- | --- |
| `IS` | 1e-15 A | 1e-16 A |
| `BF`, `BR` | 100, 1 | |
| `VAF`, `VAR` | 0, no Early effect | |
| `IKF`, `IKR`, `ISE`, `ISC` | 0, no effect | |
| `NE`, `NC` | 1.5, 2 | |
| `CJE`, `CJC` | 0 F | |
| `VJE`, `VJC` | 0.75 V | |
| `MJE`, `MJC` | 0.33 | |
| `FC` | 0.5 | |
| `TF`, `TR` | 0 s | |
| `EG`, `XTI`, `XTB` | 1.11 eV, 3, 0 | |

With 10 µA into a transistor with connected base and collector, the default `IS` gives
595.3 mV in SPICECraft and 654.9 mV in ngspice. With `IS=1e-15` both give 595.3 mV. The
emission coefficients `NF` and `NR` are always 1.

#### MOSFETs, level 1 (`NMOS`, `PMOS`)

| Field | SPICECraft | ngspice 44.2 |
| --- | --- | --- |
| `VTO` or `VT0` | 0.7 V for NMOS, −0.7 V for PMOS | 0 V |
| `KP` | 2e-5 A/V² | |
| `LAMBDA`, `GAMMA` | 0 | |
| `PHI` | 0.6 V | |
| `W` | 10 µm | 100 µm |
| `L` | 1 µm | 100 µm |
| `M` | 1 | |
| `LD` | 0 | |
| `IS` | 0 A, no current in the body junctions | 1e-14 A |
| `JS` | 0 | |
| `AD`, `AS`, `PD`, `PS` | 0 | |
| `CGSO`, `CGDO`, `CGBO` | 0 | |
| `CBD`, `CBS`, `CJ`, `CJSW` | 0 | |
| `PB`, `MJ`, `MJSW`, `FC` | 0.8 V, 0.5, 0.5, 0.5 | |

`W`, `L` and `M` are device options. The first two can also stand in the model. A device
without any field has a ratio `W/L` of 10 in SPICECraft and 1 in ngspice. At 5 V supply,
2 V gate voltage and a 1 kΩ load, the drain is at 4.831 V in SPICECraft and 4.960 V in
ngspice. Set `VTO`, `W` and `L` to get the same result. See
[geometry](#mosfet-geometry), [gate overlap](#mosfet-gate-overlap) and
[body junctions](#mosfet-body-junctions).

#### Junction field-effect transistors (`NJF`, `PJF`)

| Field | SPICECraft | ngspice 44.2 |
| --- | --- | --- |
| `VTO` | −2 V for both types | |
| `BETA` | 1e-4 A/V² | |
| `LAMBDA` | 0 | |
| `IS`, `N` | 1e-14 A, 1 | |
| `CGS`, `CGD` | 0 F | |
| `PB`, `FC` | 1 V, 0.5 | |
| `EG`, `XTI` | 1.11 eV, 0 | |
| `TCV`, `BEX` | 0 | |
| area, `M` (device options) | 1, 1 | |

ngspice 44.2 calculates with `XTI=0` if the field is omitted, although `showmod` prints 3.
See [junction field-effect transistors](#junction-field-effect-transistors).

#### Switches (`SW`, `CSW`)

`RON`, `ROFF`, `VT`, `VH`, `IT` and `IH` are in the
[switch table](#switches). The first state is `OFF`. ngspice 44.2 has
the same defaults.

### Resistor temperature coefficients

```spice
Iread 0 sense 1m
Rprobe sense 0 100 platinum
.MODEL platinum R(TNOM=0 TC1=3.9083m TC2=-577.5n)
.DC TEMP 0 100 25
```

The [Pt100 example](spice-core/examples/pt100.cir) uses the positive-temperature
branch of the Callendar–Van Dusen equation. For a temperature difference
Δ = T − TNOM in °C, the effective resistance is
`Rnom × (1 + TC1 × Δ + TC2 × Δ²)`. At 100 °C the 100 Ω probe measures
138.5055 Ω. The model assumes the device is at ambient temperature and
does not calculate self-heating.

- [Resistor cards](spice-core/tests/parser_resistor_temperature.rs) require
  an explicit nominal resistance. An optional `R` or `RES` model name can
  precede or follow the value. Set `TNOM` on the model. Both the operating
  temperature and TNOM default to 27 °C. Both coefficients default to zero.
- `R1 a b 1k TC=2m TC2=5u` sets the coefficients directly. `TC` and `TC1`
  are aliases. The last assignment wins. An [instance override](spice-core/tests/resistor_temperature_assembly.rs)
  replaces only that coefficient, including when set to zero. Inline values
  and coefficients may use [parameter expressions](spice-core/tests/resistor_temperature_step.rs).
- [DC sweeps and sensitivities](spice-core/tests/integration_resistor_temperature.rs)
  use nominal resistance as the independent parameter. Conductance and thermal
  noise use the effective resistance. A sweep of the resistance may use either
  sign, but not zero. A temperature that reverses the sign, or a resistance or
  conductance that is not finite, fails the trial and restores the original
  settings.

### Negative resistors

A [negative resistance](spice-core/tests/integration_negative_resistor.rs)
keeps its sign, as in ngspice 44.2. Such a resistor delivers power, so a
circuit with one can be unstable. A transient run then grows without limit, or
stops at the step limit. With `UIC`, the startup check covers circuits of
resistors, capacitors, inductors and independent sources. If the circuit also has
a diode or a controlled source, give a maximum step well below the shortest time
constant, or the first values can be far off. Zero is an error. When a negative resistor cancels the
rest of a node exactly, only the 1 pS shunt sets its voltage, which is then very
large. `.NOISE` refuses a circuit with a negative resistor,
because it has no thermal noise of its own. Negative capacitances and
inductances are errors.

### Mutual inductance

Use `Kname Lprimary Lsecondary coefficient` on a flat deck. Either winding
may be declared later. The coefficient is a complete scalar expression,
including any continuation lines. Its signed value must be finite and
within [−1, 1]. Each name must resolve to a distinct positive inductor.
The solver uses the terminal order of each winding and the sign of the
coefficient. A second K card for the same unordered pair is an error.

For example, `K1 L1 L2 {0.5 + 0.3}` gives 0.8 mH of mutual inductance
between two 1 mH windings. The parser checks each pair. It does not establish
passivity of an entire multi-winding inductance matrix. Hierarchical K cards
and parameter sweeps of coupling coefficients remain unsupported.

### Diode charge and reverse recovery

The [recovery example](spice-core/examples/diode_recovery.cir) compares two
diodes with the same series resistance and zero-bias junction capacitance.

- `CJO` (also `CJ0` or `CJ`) sets the zero-bias depletion capacitance in farads.
  The model uses the same
  [graded junction law](#bipolar-junction-capacitance-and-transit-times) as a
  bipolar junction, with potential `VJ` or `PB` (default 1 V), grading
  coefficient `M` or `MJ` (default 0.5) and forward continuation fraction
  `FC` (default 0.5).
- `TT` specifies the transit time in seconds. Diffusion charge equals
  `TT × Ij`, where `Ij` is the intrinsic junction conduction current.
  Both `CJO` and `TT` default to zero. Temperature changes affect junction
  potential, capacitance and conduction. Transit time stays fixed.
- [Transient analysis](spice-core/tests/integration_diode_storage_transient.rs)
  integrates total charge and solves for the junction voltage behind `RS`
  at every trial. Only a converged step updates the stored charge.
- [AC and pole-zero analysis](spice-core/tests/integration_diode_storage_ac.rs)
  retain a private junction voltage for dynamic diodes with series resistance.
  Its capacitance is the sum of depletion capacitance and `TT × dIj/dVj`.
  The private voltage stays out of the public node and branch lists.
- [Noise](spice-core/tests/integration_diode_storage_noise.rs) propagates
  junction shot noise and series resistance noise from their physical terminals.
  [Distortion](spice-core/tests/integration_diode_storage_distortion.rs) uses
  the local charge derivatives and rejects a nonlinear bias at `FC × VJ`.

### Reverse diode breakdown

In the [breakdown example](spice-core/tests/dialect/v1/breakdown-nominal.cir),
a 6 V supply drives a 1 kΩ resistor and a diode with its anode grounded.
The cathode settles near 5 V at 1 mA.

```spice
V1 in 0 6
R1 in n 1k
D1 0 n Dm
.model Dm D(IS=1e-14 BV=5 IBV=1m)
.op
```

For a standalone `D` or `DIODE` model, `BV` enables breakdown at a
specified reverse voltage magnitude in volts. `IBV` sets the nominal
reverse current there in amperes (default 1 mA). `NBV` sets the reverse
emission coefficient (default `N`). All three must be finite and positive.
Omitting `BV` disables breakdown and makes either companion field invalid.
[Global expressions and flat parameter sweeps](spice-core/tests/parser_diode_breakdown.rs)
can set each field. Nested diodes follow [subcircuit model scope](#subcircuit-model-scope).

Let `IS` and `VT` include the [operating temperature](#semiconductor-temperatures).
For a junction voltage `Vj` below `−K`, the anode-to-cathode current is
`−IS × exp((−Vj − K) / (NBV × VT))`. The positive knee magnitude `K` is
`BV − NBV × VT × y`, with `y` the positive root of
`expm1(y) − NBV × y = IBV / IS − BV / VT`. For
`IBV ≤ IS × BV / VT` the knee stays at `BV` and the specified current
may differ substantially from the actual leakage. The model requires
positive finite `IS` and a finite knee above `3 × N × VT` at each
operating temperature. Series resistance adds the terminal drop `I × RS`.

DC, AC, transient and distortion use the same junction law. The charge
term `TT × Ij` includes reverse conduction. Noise includes ordinary shot
and series thermal noise. Avalanche multiplication noise, breakdown
temperature coefficients and diode area or multiplicity scaling are
outside this model. Strict input rejects unsupported fields such as
`TCV` and extra instance options. Compatibility input ignores them and
[lists a warning](spice-core/tests/netlist_warnings.rs) for each. The qualified cases cover only the listed model subset.

### Bipolar junction capacitance and transit times

For NPN and PNP transistors, `CJE` and `CJC` specify zero-bias depletion
capacitance at the base-emitter and base-collector junctions. Both default to
zero. `VJE` and `VJC` default to 0.75 V, grading coefficients `MJE` and `MJC`
to 0.33, and the forward-bias fraction `FC` to 0.5. In forward-positive
coordinates, each junction follows `C(V) = C0 / (1 − V/VJ)^M` up to `FC × VJ`.
Above that voltage, capacitance continues along the tangent. Temperature
changes [rescale the potential and capacitance](spice-core/tests/integration_bjt_depletion_temperature.rs)
from their nominal values.

- AC and pole-zero analyses use the differential capacitance at the DC bias.
- Transient analysis [integrates charge](spice-core/tests/integration_bjt_depletion.rs)
  for each junction independently. Use `MJE=0 MJC=0` for the
  [constant capacitance model](spice-core/tests/integration_bjt_capacitances.rs).
- [Distortion analysis](spice-core/tests/integration_bjt_distortion.rs) includes
  the second and third charge derivatives at each harmonic frequency. A bias
  exactly at a nonlinear continuation point has no unique third derivative
  and returns an error.

Forward and reverse transit times `TF` and `TR` add diffusion charge to
the base-emitter and base-collector junctions respectively. Both are in
seconds, must be finite and nonnegative, and default to zero. In the
Ebers–Moll transport model the signed charge is `s × τ × IS × expm1(sV/VT)`,
where `s` is +1 for NPN and −1 for PNP. `IS` and `VT` use the operating
temperature. The corresponding capacitance is `τ × IS × exp(sV/VT) / VT`.
The transport current uses the full saturation current before division by
`BF` or `BR`. The formula above applies when the Early effect is disabled.
[Knee currents](#bipolar-knee-currents-and-base-leakage) reduce both the
transport current and the forward charge.

[AC and pole-zero tests](spice-core/tests/integration_bjt_transit_ac.rs)
check both bias directions and the contribution of graded depletion.
[Transient tests](spice-core/tests/integration_bjt_transit_transient.rs)
check the base-current response, including the `BF × TF` time constant
in the [turn-off example](spice-core/examples/bjt_turnoff.cir).
[Distortion tests](spice-core/tests/integration_bjt_transit_distortion.rs)
use analytical derivatives for both junctions. The reverse contribution
differs from [ngspice 44.2](NGSPICE.md).

Negative capacitances and nonzero legacy leakage factors `C2` and `C4`
are rejected.

### Bipolar Early effect

Use `VAF` (alias `VA`) for forward Early voltage and `VAR` (alias `VB`) for
reverse Early voltage in volts. Both [default to zero](spice-core/tests/parser_bjt_early.rs),
disabling that direction. Signed values are accepted if their reciprocals
are finite. For multiple assignments the last spelling in the model wins.

With forward-positive junction voltages `u = s × Vbe` and `v = s × Vbc`,
the reciprocal normalized base charge is `D = 1 − v/VAF − u/VAR`.
Omit each term with a zero denominator. The collector-to-emitter transport
current is multiplied by D. The base recombination currents retain their
original values. [DC and AC tests](spice-core/tests/integration_bjt_early_ac.rs)
also check the resulting gain, output noise and transfer poles and zeros.

For `u > 0`, D multiplies the forward diffusion charge. A changing
collector voltage can therefore cause [base-emitter displacement current](spice-core/tests/integration_bjt_early_transient.rs)
even with the base and emitter voltages held constant. Reverse diffusion
charge is independent of D. [Distortion](spice-core/tests/integration_bjt_early_distortion.rs)
includes mixed second- and third-order terms. With active Early modulation
and nonzero `TF`, bias within 1 µV of the forward-charge transition at
zero Vbe is rejected for distortion because the derivative depends on
which side is selected.

### Bipolar knee currents and base leakage

`IKF` (alias `IK`) and `IKR` are the forward and reverse knee currents.
`ISE` with emission coefficient `NE` and `ISC` with `NC` add leakage at the
base-emitter and base-collector junctions. The four currents are in amperes,
nonnegative and default to zero, which disables each effect. `NE` defaults
to 1.5 and `NC` to 2. If a card sets both `IKF` and `IK`, the last one wins.

With `IF = IS × expm1(u/VT)`, `IR = IS × expm1(v/VT)` and D from the Early
effect, the static equations for forward-positive voltages are

```text
q2 = IF/IKF + IR/IKR
qb = (1 + √(1 + 4 q2)) / (2 D)
Ic = (IF − IR)/qb − IR/BR − ISC × expm1(v/(NC × VT))
Ib = IF/BF + ISE × expm1(u/(NE × VT)) + IR/BR + ISC × expm1(v/(NC × VT))
```

For `u > 0` the forward diffusion charge is `TF × IF/qb`. Reverse charge
does not depend on qb. `ISE` scales with temperature by the IS factor to the
power 1/NE divided by the beta factor, and `ISC` likewise with NC. The knee
currents are independent of temperature. The solver refuses models with
`IS × (1/IKF + 1/IKR)` of 0.25 or more, because qb loses its real value
under reverse bias.

- [Tests against these equations](spice-core/tests/integration_bjt_base_charge.rs)
  cover both polarities, saturation, reverse operation, the injection limits,
  temperature, AC charge, noise and transient charge delivery.
- [Comparisons with ngspice](NGSPICE.md#bjt-knee-currents-and-base-leakage)
  include Gummel and output curves of a 2N3904 card.
- `.DISTO` returns an error for a transistor with any of the four currents.
- Terminal resistances `RB`, `RC` and `RE` and the bias dependence of `TF`
  through `XTF`, `VTF` and `ITF` are not modeled. Strict input refuses them.

An ideal voltage source of 2 V straight across the junction of a transistor with
a knee current can stop the run with `transient solve failed`. A
[`UIC` start](#initial-conditions) through a capacitor can also stop.

In a circuit from a netlist, a transistor with one of the four currents is not a
`BJT` element, so `downcast_ref::<BJT>()` returns `None` for it.

### MOSFET geometry

The Level 1 channel uses a drawn length `L` and width `W` in metres. Each
instance can override the dimensions in its model. The model's lateral
diffusion `LD` defaults to zero. Diffusion at both ends shortens the channel
to `Leff = L − 2 × LD`. The engine checks that `LD` is nonnegative and
`Leff` is positive after applying the instance dimensions.

The instance multiplier `M` defaults to one and accepts positive fractional
values. At the operating temperature the channel factor is
`β = M × KP(T) × W / Leff`. A multiplier of two represents two identical
transistors in parallel. The [scaling tests](spice-core/tests/integration_mosfet_scaling.rs)
check both channel orientations in the linear and saturation regions.
The [noise and distortion tests](spice-core/tests/integration_mosfet_parallel.rs)
compare three devices with one instance using `M=3`. Independent channel noise
adds in power while harmonic currents add coherently.

In the [parallel MOSFET sweep](spice-core/examples/mosfet_parallel.cir),
`L=2.5u` and `LD=0.25u` give an effective length of 2 µm. At 1 V of
overdrive each channel draws 400 µA. With a 500 Ω load tied to 5 V, the
output falls from 4.8 V at `M=1` to 4.2 V at `M=4`.

An instance accepts `W`, `L`, `M`, `AD`, `AS`, `PD` and `PS`. Strict import
refuses every other word on the card, such as `TEMP`, `OFF` or `IC`.
Compatibility import ignores most of them.

### MOSFET threshold

The Level 1 model covers enhancement devices. `VTO` is zero or positive for an
NMOS and zero or negative for a PMOS. The device equations use its magnitude,
so they cannot describe a depletion device, which conducts at zero gate
voltage. Strict import refuses the other sign and names the model line. If a
subcircuit call sets the value, the message names the instance too. `VT0` is
the same parameter. ngspice uses the last of the two, and strict import refuses both.
Compatibility import still reads the magnitude. A parameter sweep that moves a
valid threshold through zero is an error in both modes.

### MOSFET gate overlap

The Level 1 model accepts three fixed gate overlap coefficients in F/m. All
default to zero. Capacitance stays attached to the physical pins if the channel reverses.

| Model field | Physical terminals | Capacitance |
| --- | --- | --- |
| `CGSO` | Gate and source | `M × CGSO × W` |
| `CGDO` | Gate and drain | `M × CGDO × W` |
| `CGBO` | Gate and bulk | `M × CGBO × Leff` |

The [AC and pole-zero tests](spice-core/tests/integration_mosfet_overlap_ac.rs)
compare terminal currents and amplifier poles with equivalent discrete capacitors.
Each branch keeps a separate charge history for [transient analysis](spice-core/tests/integration_mosfet_overlap_transient.rs),
including initial conditions and variable timesteps.

In the [drain ramp example](spice-core/examples/mos_gate_feedthrough.cir), the
MOSFET is off. A 0.2 V rise in 100 ns injects 20 µA through the 10 pF gate-drain
capacitance. The gate sees 36 pF in total and a 10 kΩ resistance to ground. Its
voltage peaks at 48.507 mV and decays with a 360 ns time constant.

### MOSFET body junctions

Each Level 1 junction has a bottom and a sidewall. The instance supplies
drain and source areas `AD` and `AS` in m² and perimeters `PD` and `PS` in m.
The model supplies `CJ` in F/m² and `CJSW` in F/m. All six values default to
zero and must be finite and nonnegative. Channel width and length do not
supply missing diffusion dimensions.

| Junction | Zero-bias bottom capacitance | Zero-bias sidewall capacitance |
| --- | --- | --- |
| Bulk to drain | `CBD` if specified, otherwise `CJ × AD` | `CJSW × PD` |
| Bulk to source | `CBS` if specified, otherwise `CJ × AS` | `CJSW × PS` |

The absolute bottom capacitances `CBD` and `CBS` are in farads. An explicit
zero suppresses the area term on that terminal and retains its sidewall.
The instance multiplier `M` scales both terms. The junctions stay on their
physical pins when the channel reverses.

The built-in potential `PB` defaults to 0.8 V. The bottom and sidewall
grading coefficients `MJ` and `MJSW` each default to 0.5, independently.
The forward-bias fraction `FC` defaults to 0.5. Use positive `PB`, coefficients
between 0 and 1 inclusive, and `0 ≤ FC < 1`. Let `v` be the bulk voltage
relative to the diffusion for NMOS, or its negative for PMOS. Up to
`FC × PB` each term contributes `C₀ × (1 − v/PB)^(-m)` with its own grading
coefficient `m`. Beyond that point its capacitance follows the tangent.
Set a grading coefficient to zero for constant capacitance. The engine
adjusts each contribution for temperature before adding their charges.

In the [drain geometry example](spice-core/examples/mosfet_geometry.cir),
100 µm² of area and 50 µm of perimeter contribute 10 pF and 5 pF at zero
bias. With `M=2.5`, the total of 37.5 pF and the 1 kΩ resistor give a
half-power frequency of 4.244 MHz. The [mixed grading tests](spice-core/tests/integration_mosfet_sidewall.rs)
also check the charge under bias reversal. The [harmonic tests](spice-core/tests/integration_mosfet_sidewall_disto.rs)
verify second- and third-order distortion when the two coefficients differ.

[AC and pole-zero analyses](spice-core/tests/integration_mosfet_depletion_ac.rs)
use the slope of charge at the DC bias. [Transient analysis](spice-core/tests/integration_mosfet_depletion_transient.rs)
tracks each terminal charge separately. In the [charging example](spice-core/examples/mosfet_depletion.cir),
a current of 1 µA delivers 1 pC in 1 µs. The fixed 1 pF capacitor reaches 1 V.
The junction begins at 1 pF and loses capacitance under reverse bias, reaching
1.3125 V. [Distortion analysis](spice-core/tests/integration_mosfet_depletion_disto.rs)
includes both charge derivatives and rejects a bias on a nonlinear continuation
boundary.

#### Body diode current

In the Level 1 model, `IS` is the saturation current of each body junction
in amperes. `JS` is the saturation current density in A/m². Both are finite,
nonnegative and default to zero for compatibility with channel-only decks.
Specify `IS=1e-14` to match the default absolute current in ngspice MOS1.

| Instance geometry and model | Source saturation current | Drain saturation current |
| --- | --- | --- |
| `JS`, `AS` and `AD` all positive | `M × JS × AS` | `M × JS × AD` |
| Any of the three absent or zero | `M × IS` | `M × IS` |

These are nominal values. At absolute temperature `T` each value is scaled
by `exp(Eg(Tnom)/VTnom − Eg(T)/VT)`, with thermal voltage `VT = kT/q` and
silicon bandgap `Eg(T) = 1.16 − 7.02e−4 × T²/(T + 1108)` in eV.
For polarity `p` of +1 for NMOS and −1 for PMOS, current from the bulk to
each diffusion is `p × Isat × expm1(p × V(bulk,pin)/VT)`. The exponential
remains continuous in reverse bias. See the [ngspice comparisons](NGSPICE.md#level-1-mosfets)
for the difference near three thermal voltages of reverse bias.

In the [body diode sweep](spice-core/examples/mosfet_body_diode.cir) the
drain and source are grounded. Their saturation currents sum to 22.5 pA.
Increasing the injected current from 10 µA to 1 mA raises the bulk voltage
from 336.36 to 455.47 mV, or 59.56 mV per decade at 27 °C.

[Current and charge tests](spice-core/tests/integration_mosfet_body_current.rs)
compare both polarities with explicit diodes. The [spectrum tests](spice-core/tests/integration_mosfet_body_spectrum.rs)
check independent junction shot noise and the combined harmonic currents
from conduction and depletion. The Rust method `Mosfet::ids` continues to
report only the drain-to-source channel contribution.

### Junction field-effect transistors

A [level 1 JFET](spice-core/examples/jfet_amplifier.cir) uses a J card with
drain, gate, source and an NJF or PJF model. Both use a normalized threshold.
With the default VTO of −2 V a device conducts at zero gate bias. For a channel
overdrive u above cutoff and drain voltage x in local channel coordinates,
`h = min(u,x)` and `Id = BETA × h × (2u − h) × (1 + LAMBDA × x)`.
[Reversing the leads](spice-core/tests/elements_semiconductor_jfet.rs) changes
the injecting terminal. The derivative with respect to external drain voltage
then includes the local transconductance.

Each gate junction uses Shockley current down to −3 times its effective thermal
voltage, then a smooth inverse-cubic continuation toward reverse saturation.
The [transient solver](spice-core/tests/integration_jfet_bias.rs) reevaluates
the terminal currents at each Newton trial. AC and pole-zero analysis use the
same biased Jacobian. The model defaults to 27 °C. Use external resistors
for nonzero source or drain resistance. The [model tests](spice-core/tests/parser_jfet_models.rs)
cover invalid values, model selection and nested devices.

The solver limits each forward gate-voltage step during Newton iteration
and checks convergence against the proposed physical bias. This allows
[gate voltages above 80 × N × VT](spice-core/tests/jfet_forward_bias.rs).
At −150 °C, the [cold JFET example](spice-core/examples/jfet_gate_bias.cir)
splits a 1 mA gate drive between two grounded diffusions. With `IS=1e-21`
and `N=1.2`, the gate reaches 1.17355 V. Reducing the drive to 100 µA
lowers that voltage by 29.32 mV. The same junction equation determines
[charging currents](spice-core/tests/integration_jfet_forward_transient.rs)
and [harmonic amplitudes](spice-core/tests/integration_jfet_forward_disto.rs).

The [JFET charge tests](spice-core/tests/integration_jfet_depletion.rs) cover
`CGS` and `CGD`, the gate-source and gate-drain capacitances at zero bias.
Both default to zero. Each physical junction follows the graded depletion
law with exponent 0.5, potential `PB` (default 1 V) and forward continuation
fraction `FC` (default 0.5). Reversing the channel preserves each junction's
terminals. Frequency-domain analyses include the incremental capacitances.
Transient analysis tracks both junction charges independently, and
[distortion](spice-core/tests/integration_jfet_charge_distortion.rs) includes
their second and third derivatives away from `FC × PB`.

For `J1 d g s JN AREA=2 M=3`, each instance multiplies the nominal BETA,
IS, CGS and CGD by six. Both factors must be positive. The model accepts a positional
area after the model name. The [temperature tests](spice-core/tests/integration_jfet_temperature.rs)
check the following laws. Here r is the kelvin temperature ratio to TNOM,
Δ is the temperature difference and VT is kT/q at the operating temperature.

- Gate saturation current scales by `r^XTI × exp(EG × (r − 1) / (N × VT))`.
  The default values are XTI = 0, EG = 1.11 eV and N = 1.
- Threshold shifts by `VTOTC × Δ` when specified, otherwise by `−TCV × Δ`.
- BETA scales by `1.01^(BETATCE × Δ)` when specified, otherwise by `r^BEX`.

Both channel coefficients default to no change. Explicit zero VTOTC and
BETATCE override the alternative coefficients.

### Switches

| Switch model | Parameters | Default |
| --- | --- | --- |
| `SW` for `S` elements | `RON`, `ROFF`, `VT` and `VH` in volts | 1 Ω, 1 TΩ, 0 V, 0 V |
| `CSW` for `W` elements | `RON`, `ROFF`, `IT` and `IH` in amperes | 1 Ω, 1 TΩ, 0 A, 0 A |

A switch conducts through `RON` when its control exceeds the threshold. At exactly the
threshold it stays off, while ngspice conducts in an operating point, so a switch with
the default threshold and an idle control differs. Set a positive `VT` or `IT` to avoid
the tie. Strict input
refuses `IT` and `IH` on `SW`, and `VT` and `VH` on `CSW`.

Voltage and current switches select their resistance from the previous bias and must
settle before the solver accepts the operating point. A current switch compares `IT` with
`I(V)` of its sensing source, which is positive when current enters the source's positive
terminal. This is the direction that F and H sources and `.MEAS` use. Put a 0 V source in
series with the branch to measure, with its positive terminal on the incoming side.

#### Switch hysteresis

`VH` and `IH` add a hold band on each side of the threshold. They are half-widths,
so `VT=1 VH=.5` closes above 1.5 V and opens below 0.5 V. Between those limits, both
included, the switch keeps its state. A negative or non-finite value fails.

```spice
S1 out 0 ctl 0 Sw ON
.model Sw SW(RON=1k ROFF=1G VT=1 VH=.5)
```

The optional `ON` or `OFF` after the model name sets the state for a control that
starts inside the band. The default is `OFF`. Both flags work on `S` and `W`, although
ngspice 44.2 ignores `ON` on `W`. Without a band they have no effect. `IC=` and the
`VSWITCH` and `ISWITCH` models are unsupported.

| Analysis | State of a switch with a band |
| --- | --- |
| `.OP` and the bias of `.AC`, `.TF` and other small-signal analyses | Settled from the flag |
| `.DC`, including `TEMP` and component targets | Settled from the flag at the first point, then carried in sweep order |
| Inner sweep of a nested `.DC` | Restarted from the flag for each outer point |
| `.STEP PARAM`, `.STEP TEMP` and Monte Carlo trials | Settled from the flag in every trial |
| `.TRAN` | Starts from the operating point. With `UIC`, settled from the flag and the control at time zero |

The solver finds the states in two steps:

1. It solves the circuit and keeps each switch in the state that it starts with.
2. When the circuit has converged, an open switch closes if its control is above the band. A
   closed switch opens if its control is below the band. All these switches change together,
   and the solver solves again. This repeats until no switch has to change.

An intermediate Newton iterate does not latch a switch in these steps. In ngspice it can. If
several settled states exist, the result is the one reached from the flags. The solver does
not search for the others.

The analysis fails if the same states come back, as they do at the operating point of a
relaxation oscillator. Run it with `.TRAN ... UIC`. A symmetric pair of cross-coupled switches
can fail in the same way. Give them opposite flags to select one side.

Sometimes the circuit has no solution while the switches are held. For an operating point, the
solver then lets the switches follow the Newton iterates until the circuit settles. Some of
these changes may not be necessary, so the solver sets switches back to their flags as long as
the circuit settles with fewer changes. If either of two switches can keep its flag, the one
listed first keeps it. One case remains: some switches can stay closed only because they hold
each other, if other switches must also change.

In a transient run, each time step uses only the two steps above. If the circuit has no
solution there, the step fails and the run tries a shorter one.

The [hysteresis tests](spice-core/tests/switch_hysteresis.rs) check both directions of
a sweep, trials in different orders and worker counts, and an oscillator against its
closed-form period within 1 ns. The transient limits for
[brief excursions](#switching-instants) matter more here, since a
missed crossing leaves the wrong state for the rest of the run.

### Semiconductor temperatures

Let r be the ratio of operating temperature to TNOM in kelvin. The default
thermal voltage is kT/q using the SI defining constants. At 27 °C this gives
25.864925786 mV.

For a diode, explicit VT overrides the default at TNOM. Thermal voltage scales by
r. The model scales nominal saturation current by
`r^(XTI/N) × exp(EG × (1 − 1/r) / (N × VTnom))`. Defaults are TNOM = 27 °C,
EG = 1.11 eV and XTI = 3. N and RS stay fixed. VJ is a junction potential.

For an NPN or PNP transistor, IS scales by
`r^XTI × exp(EG × (1/VTnom − 1/VT))`. BF and BR scale by `r^XTB`. XTB defaults
to zero. The [BJT tests](spice-core/tests/integration_bjt_temperature.rs) check
both polarities, reverse operation and small-signal gain. Temperature sweeps reject
built-in transistor models without temperature support. Ideal capacitor and
inductor values remain fixed.

The [Level 1 MOSFET model](spice-core/tests/integration_mosfet_temperature.rs)
scales KP by `r^(-3/2)` and adjusts the surface potential and threshold using
the temperature-dependent silicon bandgap. The model handles NMOS and PMOS
in both terminal orientations with an enhancement-mode |VTO| convention.
Explicit `IS` or `JS` enables [body diode current](#body-diode-current).
The model omits intrinsic channel charge, process-derived parameters and
instance TEMP overrides. A declared level other than 1
returns an error.

[Temperature tests](spice-core/tests/integration_temperature.rs) compare a current-driven
diode to the inverse Shockley equation within 2 µV, including series resistance and
non-default model coefficients.

## Analyses

### DC operating point and sweeps

The [convergence limits](#convergence-limits) and the
[recovery searches](#dc-recovery-searches) describe how the solver finds an operating point.

- `.DC target start stop increment` and `AnalysisRequest::DcSweepStep` use a signed
  increment. Decimal suffixes are scaled before conversion to `f64`. Grid arithmetic uses
  the decimal representations of the resulting values. A stop between samples is excluded.
- `AnalysisRequest::DcSweep` takes a point count. It includes both endpoints for two or
  more points. A single point uses the start value.
- Supply two ranges to [sweep two distinct targets](spice-core/tests/nested_dc_sweep.rs).
  For example, `.DC V1 0 1 0.1 R1 3k 1k -1k` produces 33 samples. The voltage runs
  from 0 to 1 V at each resistance, first 3 kΩ, then 2 kΩ and finally 1 kΩ.
  `DCSweepAnalysis::sweep_2d` accepts two `DcSweepRange` values by reference.
  `NestedDCSweepResult` stores the grids once each. Read a voltage row at
  `node_voltages[outer_index * inner_values.len() + inner_index]`.
  The sample limit applies to the product of the two grid lengths.
- All forms accept independent voltage and current sources, resistors in ohms
  and `TEMP` in °C. Element names are case-insensitive. Use a full name such as
  `X1.Rload` to sweep a single subcircuit instance. Resistance may have
  either sign but not be zero, and temperatures must exceed −273.15 °C. Both bounds
  must be valid even when the stop falls between samples. Sweeps permit up to
  1,000,000 samples and restore all original values on success or error.
- `.DC TEMP 100 -20 -35` visits 100, 65, 30 and −5 °C. A fixed `.TEMP` applies
  again after the sweep. Use `.STEP TEMP LIST` for an arbitrary sequence.
  `DCSweepResult::source_name` and `source_values` store the requested target
  and its actual grid. `ParamSweepAnalysis::sweep_source` accepts only supplies.

[DC tests](spice-core/tests/integration_dc_analysis.rs) check the 1 kΩ and 2 kΩ divider,
a current sink's sign, the diode differential resistance, switch feedback and source
restoration. [Grid tests](spice-core/tests/parser_dc_sweep.rs) cover fractional steps,
including a 3 nV step ending exactly at 9 nV.

### DC transfer function

- `.TF V(node) source` linearizes at the DC bias. A unit input drive gives the output
  gain in V/V for a voltage source or V/A for a current source. A separate 1 A output
  injection with independent drives suppressed gives the output resistance. Both
  resistances are in ohms. The solver's 1 pS node shunts affect very high impedances.
  Use `.TF V(a,b) V1` for a [differential
  output](spice-core/tests/integration_differential_transfer.rs). The test
  current flows into a and out of b. Swapping terminals reverses gain and keeps
  output resistance unchanged.
- `.TF I(Vsense) Vin` measures the small-signal current entering the positive
  terminal of an independent voltage source. Gain is A/V for voltage drive
  and A/A for current drive. Insert a 0 V source in series with a load to
  sense current without changing its DC bias. A nonzero source sets the
  nominal bias before linearization. Reversing a zero-volt sensor reverses
  the gain. Both source names support case-insensitive hierarchical lookup.
  The [current transfer tests](spice-core/tests/integration_current_transfer.rs)
  include a floating sensor and a biased diode.
- Output resistance at a current sensor is `−1 / I(Vsense)` with a 1 V
  increment on that source, all other independent increments zero and
  dependent sources active. This retains negative resistance. When the
  input and sensor are the same source, both impedances are identical.
  Call `TransferFunctionAnalysis::run_current(&circuit, "Vin", "Vsense")`
  from Rust. The existing result and CSV output label is `I(Vsense)`.

In the [feedback example](spice-core/examples/current_transfer.cir), a
transconductance of 2 mA/V drives two parallel 1 kΩ loads. An F source
withdraws an additional half of the sensed load current. The drive splits
into `I + I + 0.5 I`, giving a gain of 0.8 mA/V. The sensor sees 2.5 kΩ
because the dependent source remains active during the resistance test.

### DC sensitivity

Use `.SENS` to find how one DC output changes with each independent supply
and resistance. The output can be a voltage, a difference between two
voltages or the current entering the positive terminal of an independent
voltage source.

| Directive | Output | Derivative units for V, I and R |
| --- | --- | --- |
| `.SENS V(out)` | Node voltage | V/V, V/A, V/Ω |
| `.SENS V(a,b)` | Voltage at a minus voltage at b | V/V, V/A, V/Ω |
| `.SENS I(Vsense)` | Current through Vsense | A/V, A/A, A/Ω |

The [bridge example](spice-core/examples/bridge_sensitivity.cir) has a
1.25 V differential output. Increasing the 1.5 kΩ meter resistance by 1 Ω
raises the reading by about 417 µV. Reversing the probe reverses the
voltage and its derivatives.

The [current example](spice-core/examples/current_sensitivity.cir) sends
1.091 mA through a 3 kΩ load. A 1% increase in that resistance lowers the
current by about 0.818%. The fractional change per unit fractional change
of parameter `p` is the normalized sensitivity `(p/y) × dy/dp`. If the bias
`y` is zero, this column reports zero and the raw derivative remains
available. A zero-bias current drive into 1 kΩ gives about 1000 V/A.

A single [adjoint solve](spice-core/tests/integration_sensitivity_ports.rs)
uses the DC Jacobian at the nominal operating point. The output sets the
right-hand side of the transposed system. For a voltage difference, the
two nodes receive opposite signs. For current, the source branch receives
a unit entry. This includes nonlinear device conductances and feedback.
Ideal C and L values have zero DC sensitivity. Model parameters,
controlled-source gains and AC sensitivity are outside this report.

Rust callers can use `SensitivityAnalysis::run_differential` for a voltage
pair and `run_current` for a voltage-source branch. Voltage outputs return
`SensResult`. A current output returns `CurrentSensResult` with the declared
source name, signed bias current and sensitivity rows. The CSV header
[identifies the bias units](spice-core/tests/export_sensitivity.rs).

### Temperature

One top-level `.TEMP 85` sets the operating temperature in °C for the assembled
circuit, including devices inside subcircuits. The value must be finite and above
−273.15 °C. A [temperature expression](spice-core/tests/parser_temperature.rs)
such as `.TEMP {BASE + 5}` can use global parameters. Prepared `.STEP PARAM`
sweeps recompute the temperature and any dependent global parameters before
assembling each DC operating point. See the [gain sweep](spice-core/examples/parameter_gain.cir).

Use `.STEP TEMP LIST -40 27 85` to solve DC operating points in the written
order, including repeated temperatures. Use `.STEP TEMP 85 -40 -25` for a signed
increment. Only points on the decimal grid are included, up to 1,000,000 samples.
The [netlist](spice-core/examples/diode_temperature.cir) accepts one top-level
step with an optional `.OP`. The CSV axis is in °C.

On an unchanged prepared session, two or more points may run on
[private sweep workers](#sweep-workers). Each job reuses its own circuit
and restores temperatures between trials. With a single point, one worker,
`SimulationSession::from_parsed` or after `circuit_mut()`, the sweep runs
on the caller using the live circuit. Direct `ParamSweepAnalysis` calls
and `.DC TEMP` stay serial. See the [temperature study](benchmarks/temperature.md).

Rust callers can use `Circuit::set_temperature` after adding all elements and
`Circuit::ambient_temperature_c` to read the setting. New elements keep their own
temperatures until the next call. Use `ParameterSweepKind::Temperature` for a
fixed point count or `ParamSweepAnalysis::sweep_temperatures` for an ordered list.
The [example](spice-core/examples/diode_temperature.rs) uses three points.
Sweeps restore both the ambient setting and each element's previous temperature
even if a trial fails.

### Parameter sweeps with `.STEP PARAM`

For `.STEP PARAM`, model parameters and instance geometry are evaluated at the
trial temperature and parameter values before the bias solve. A model valid at its
specified temperature can be used even when its temperature law fails at 27 °C.
The [model sweep tests](spice-core/tests/model_parameter_sweep.rs) check diode and
BJT bias, resistor temperature coefficients and alias precedence. The [FET
tests](spice-core/tests/fet_parameter_sweep.rs) cover shared models and per-instance
geometry. An assignment shadowed by a later declaration or overridden on every
instance does not by itself make a sweep target eligible.

### Seeded Monte Carlo

Use `--monte-carlo NODE --runs N --tolerance FRACTION --seed U64` before the
input path or `-`. Supply a node name such as `out` and a deck with one
`.OP` or no analysis. Sweeps, probe options, measurement reports and control
blocks cannot be combined with this mode. The CLI accepts 1 to 1,000,000
trials, bounding the voltage vector to 8 MB. Use decimal unsigned integers
for the count and seed. Give the tolerance and optional `--upper-limit`
in ordinary decimal or scientific notation. For example, `0.05` gives
±5% variation and `--upper-limit -2e-3` tests for at most −2 mV.

The [CLI example](README.md#repeat-a-monte-carlo-study) waits for all draws
to succeed before writing the first CSV row. The columns are zero-based
`Trial`, integer `Seed`, fractional `Tolerance` and signed node voltage
`V(out) (V)`. A requested ceiling adds `Upper limit (V)` and `Pass`, which
is 1 when the voltage is at or below the limit and 0 otherwise. Read the
seed as an integer to preserve values above 2^53. The Rust exporter is
`spice_core::export::write_seeded_trials_csv`.

Use the Rust API to repeat a component tolerance study. This example
reports the fraction of outputs at or below 5.1 V for a divider with ±5%
variation on both resistors and the independent supply.

```rust
use spice_core::{analysis::MonteCarloAnalysis, engine::SimulationSession};

fn main() -> spice_core::Result<()> {
    let mut session = SimulationSession::from_netlist(
        "V1 in 0 10\nR1 in out 1k\nR2 out 0 1k\n",
    )?;
    session.set_sweep_workers(4)?;
    let study = MonteCarloAnalysis::new().with_runs(1000).with_tolerance(0.05);
    let result = session.run_seeded_monte_carlo(&study, "out", Some(5.1), 42)?;
    println!("trial 0 = {} V, yield = {}%", result.voltages[0], result.summary.yield_percent);
    Ok(())
}
```

Each trial multiplies nominal R, C, L and independent DC source values by
`1 + tolerance * (2*u - 1)`. The fractional tolerance must be finite and
nonnegative. Source values are signed. Voltage uses the first terminal
relative to the second, and positive current flows from first to second.
A tolerance above 1 can reverse a source. Controlled gains, model
parameters, AC settings and waveforms stay fixed. Each trial solves a
fresh DC bias. An invalid draw, for example one that reverses the sign of a
resistor, fails the run without clipping or resampling.

The uniform draw `u` in [0, 1) uses the high 53 bits of a SplitMix64 output
divided by 2^53. For seed `s`, zero-based trial `t` and assembled element
`i` among `n` elements, use output `t*n+i` starting at output zero from
state `s`. Even fixed elements occupy a slot. Keep the same assembled
order and count to replay a study. Increasing the trial count or changing
workers preserves the earlier draws. Results retain the seed, tolerance,
limit, one signed voltage per trial and the usual statistics. Yield defaults
to 100% without a limit. Failures return the first error in trial order.

Sessions from `from_netlist`, `from_netlist_strict` or `from_prepared` can
use workers. Each job reuses its own circuit for consecutive trials and
restores nominal values between draws. Jobs can run ahead of an earlier
failure. Calling `circuit_mut()` permanently selects serial execution for
this study, even if nothing is changed.
Other sessions and `MonteCarloAnalysis::run_seeded` use the live circuit
serially. Custom scalar devices participate through `get_value` and
`set_value`. Scalar values are restored after success or error. The existing
`AnalysisRequest::MonteCarlo` and `MonteCarloAnalysis::run` draw one random
seed for the whole run and stay serial. Their result does not contain the seed.
`MonteCarloAnalysis::run_with_random_seed` returns it, so that `run_seeded` can
repeat the trials.

### Worst case

`WorstCaseAnalysis` and `AnalysisRequest::WorstCase` move the same values as a
Monte Carlo study to the ends of their tolerance. They change one value at a time
to see which end lowers the output and which end raises it. Then they solve the
circuit with all the lowering ends (`best_case`, `best_value`) and with all the
raising ends (`worst_case`, `worst_value`). A divider with 10 V, two 1 kΩ resistors
and a tolerance of 0.2 gives [3.2 V and
7.2 V](spice-core/tests/integration_analysis_correctness.rs).

These limits are exact only if the output always rises or always falls with each
value, whatever the other values are. Otherwise a value between the ends, or another
combination, can give a larger spread. In a balanced bridge, for example, the supply
has no effect at the nominal values, so the two sets can miss its worst end. A Monte
Carlo study can show a larger spread, but it can also miss the limits.

### AC and noise

Use `.AC DEC n start stop` for n intervals per decade or `.AC OCT n start stop`
for n intervals per octave. Both include the start and stop at the last point on
the grid within the requested bounds. Rust callers can use `AnalysisRequest::AcPerInterval`.
The linear directive, legacy `.AC start stop count`, `AnalysisRequest::Ac` and
`ACAnalysis::new` use a total point count. Sweeps accept 1 to 1,000,000 points
and increasing finite bounds. Linear sweeps may start at zero.
Decade and octave sweeps require positive frequencies. AC returns all samples or an
error. Each solution must pass the [residual checks](#residual-checks).

Nonlinear devices require a successful DC bias.
The basic MOSFET model includes gate and body transconductance, drain output
conductance and [gate overlap capacitances](#mosfet-gate-overlap).
See the [AC tests](spice-core/tests/integration_ac_verification.rs).

[Behavioral sources](spice-core/tests/integration_behavioral_ac.rs) contribute
their linear coefficients to the AC matrix, and [nonlinear ones](#behavioral-sources) their exact
slopes at the bias. DC offsets affect the bias but contribute
no AC drive. Signed current references support independent voltage sources, inductors,
E and named H branches and stationary behavioral voltage sources. Behavioral sources add no noise. They transfer
noise and can change poles and zeros through feedback. Expressions combining time with
live references are unsupported in AC.

Use `.NOISE V(out) V1 DEC 10 10 1k` or `.NOISE V(out,ref) V1 LIN 100 1 1k` for
a single-ended or differential output. The [directive](spice-core/tests/parser_noise.rs)
uses the AC grid rules. Its named input must be an independent voltage or current
source. The kernel suppresses all signal drives when computing output noise.
The directive reports output noise. The optional summary argument is unsupported.
For [input-referred noise](spice-core/tests/integration_input_noise.rs), call
`NoiseAnalysis::run_sweep_with_input` with an independent source name and AC sweep
mode, or `run_with_input` for a fixed point count. The result includes the signed
complex transfer for a unit drive and the equivalent input density. Divide the
output density by the gain magnitude to get V/√Hz for voltage inputs or A/√Hz
for current inputs. A zero gain yields `None` for the input density.
`AnalysisRequest::NoiseSweep` accepts a `VoltageNoiseSweep`. The older Rust
request uses a total point count.

`AnalysisRequest::Noise` measures voltage noise between the output and reference nodes.
For each frequency a transposed AC solve gives the transfer from each noise source
to that voltage. The contributions and total spectral density are in V/√Hz.
`analysis::noise::total_integrated_noise` integrates power by the trapezoidal rule
and returns volts RMS. Ideal independent sources generate no noise.

Thermal noise uses the selected ambient temperature in kelvin. With no ambient
setting it defaults to 300 K. The white-noise model includes resistor thermal
noise, diode shot and series resistance noise, independent BJT base and
collector shot noise, and the long-channel MOSFET saturation approximation
with γ = 2/3. Each enabled MOSFET body junction also contributes shot noise
of `2q × |I|` in A²/Hz. It omits flicker noise and correlations.
[JFET channel noise](spice-core/tests/integration_jfet_noise.rs) uses
`4kT × (2/3) × |gm|` in A²/Hz at the DC bias, matching the level 1 NLEV=2
approximation without a separate gate shot-noise term.
BSIM3, VDMOS, switches and lossy lines return an unsupported-model error.
[Noise tests](spice-core/tests/integration_noise.rs) check RC filtering, differential
measurements, a controlled-source amplifier and a biased diode.

### Poles and zeros

Use `.PZ in+ in- out+ out- VOL PZ` for the voltage transfer between two
ports. Choose `CUR` to inject one ampere into the positive input and
withdraw it at the negative input. Choose `POL`, `ZER` or `PZ` to report
poles, zeros or both. For example, the [differential filter](spice-core/examples/rc_ports.cir)
has poles near −1408.25 and −591.75 rad/s and a zero near −666.67 rad/s.

`PoleZeroSweep::from_directive` decodes the request. The small-signal
analysis retains the DC bias. A voltage drive reuses an independent voltage
source across the input or adds an ideal voltage constraint to the AC matrix.
A current drive across an ideal voltage source is rejected. Other independent
AC drives are suppressed. [Port tests](spice-core/tests/integration_pz_ports.rs)
cover a nonlinear load, reversed ports and transfer selection.

`AnalysisRequest::PoleZero` measures the transfer from a named independent
voltage or current source to a single node voltage. The input node must be a
non-ground terminal of the source. Defaults are V1, in and out. Each pair of
real and imaginary entries represents a finite root in radians per second.
A stable pole has a negative real part. Use `.TF` for the actual DC gain.

The solver extracts the conductance and energy-storage matrices from the biased
AC equations. Replacing the output column by a unit drive gives the numerator
of the transfer. It removes algebraic constraints from both matrices, computes
their finite roots and checks the resulting frequency dependence against
fresh AC solves. The [tests](spice-core/tests/integration_pole_zero.rs) include
an RLC conjugate pair, a notch with nearly identical pole and zero frequencies,
and a current-driven unstable circuit.

The dense solver supports up to 512 unknowns. It rejects transmission lines,
BSIM3, VDMOS, nonlinear magnetic cores and time-dependent behavioral gains.
Rank decisions and cancellation of common roots are numerical. Ill-conditioned
or identically zero transfers may return an error.

### Single-tone distortion

The [diode example](spice-core/examples/diode_distortion.cir) runs a sweep with
`.DISTO DEC 2 100 100k` and selects the output with `.PRINT DISTO V(junction)`.
Omitting the probe selects `out`, then `output`, then the first non-ground node.
The CSV identifies the selected node. One voltage probe can be paired with one
sweep. The fundamental amplitude at the probe must be nonzero.

- Specify `DISTOF1 magnitude [phase]` on independent voltage or current sources.
  Magnitudes are peak values, phases are degrees and default to zero. At least
  one nonzero drive is required. Current flows from the first terminal to the
  second, as in AC. For the ngspice sign convention see [reference tests](NGSPICE.md).
- Use `.DISTO LIN n start stop` for **n interior points plus both endpoints**.
  `DEC` and `OCT` use steps per decade and octave. Frequencies must be positive.
  Two-tone excitation and a second frequency ratio are unsupported.
- `DistortionAnalysis::run_sweep` uses the same grids and `DISTOF1` drives.
  The existing `run` method and `AnalysisRequest::Distortion` use the AC
  source phasors and a fixed total sample count.

`DistortionAnalysis` computes the leading second and third harmonics of a weak
single-tone AC input about the DC operating point. It uses peak phasors and solves
the circuit again at twice and three times the drive frequency. The third harmonic
includes mixing between the fundamental and second harmonic. Levels in dB are relative
to the reference node's fundamental. Zero distortion gives −∞ dB. The combined
percentage includes only these two harmonics.

The [distortion tests](spice-core/tests/integration_distortion.rs) cover diodes with
series resistance, BJTs and basic MOSFETs. [JFET tests](spice-core/tests/integration_jfet_distortion.rs)
cover channel and gate nonlinearities, reversed leads and harmonic cancellation
in complementary pairs. Use a drive small enough to stay within
the local device region. For clipping, use transient and Fourier analysis. Switches,
nonlinear magnetic cores, BSIM3, VDMOS, varying MOS body effect and FET
region boundaries are unsupported. The legacy analysis `temperature` field must
remain at its default. Set operating temperatures on the devices for consistent bias
and derivatives.

### Transient and spectral analyses

`.TRAN step stop [start [max_step]] [UIC]` and `.TRANS` integrate from zero. A nonzero
start keeps only the requested [output window](spice-core/tests/integration_transient_window.rs)
with the original absolute times, including both ends. A maximum step applies before
and during the window.

A transient run must reach its requested stop time. It allows 100,000 accepted steps
after the initial sample and up to 32 retries per step. A failed solve must make a
strictly smaller retry possible. The requested step initializes the adaptive
controller. A source corner limits the next step to at most the initial step,
subject to the controller bounds.

A run that needs more accepted steps than the limit stops with an error. Shorten the run,
or raise the limit with `--tran-max-steps N` or
[`SimulationSession::set_transient_max_steps`](spice-core/tests/transient_step_limit.rs).
The limit also bounds the number of source events. A run keeps each source event and each
saved step in memory. For the steps, use `--tran-probe` or
`SimulationSession::visit_transient`. A larger `TSTEP` does not always reduce the number of
steps, because the error check, the source corners and the sine sources limit them too.

#### Transient step control

`.TRAN TSTEP TSTOP [TSTART [TMAX]]` controls the time steps as follows. A step is the time
between two accepted samples.

| Rule | Value |
| --- | --- |
| First step | `TSTEP` |
| Minimum step | `TSTEP / 1000`, but at least 1 ps and at most `TSTEP` |
| Maximum step without `TMAX` | 100 × `TSTEP` |
| Maximum step with `TMAX` | the smaller of `TMAX` and 100 × `TSTEP` |

After each accepted step, SPICECraft compares all node voltages with the previous sample.
The *change* is the length of the difference vector (the root of the sum of squares),
divided by the length of the voltage vector or by 1 V, whichever is larger.

- A change above 0.001 halves the next step.
- A change below 0.0001 multiplies the next step by 1.5.
- Any other change keeps the step.
- A step that the solver cannot solve is repeated with half its length.

[Source corners](#source-corners), [ramps, sines](#steps-for-sine-sources-and-ramps) and
[switches](#switching-instants) make single steps shorter.
So do the [startup checks](#integration-methods) after `UIC`. `--tran-min-step` lowers the
minimum step, and [`--tran-stats`](#transient-step-statistics) prints the number of steps.

**Small signals need `TMAX`.** The change is not an estimate of the error, and no message
tells that a step was too long. If all voltages change by less than 0.1 mV per step, the step
grows to 100 × `TSTEP`, however fast the circuit is. A large supply voltage in the same circuit
raises this limit: beside 400 V it is 40 mV. Set `TMAX` to a small part of the shortest time
constant or period. This RC circuit has a time constant of 5 µs and a 1 mV step.

```spice
V1 in 0 PULSE(0 1m 10u 0 0 1 2)
R1 in o 1k
C1 o 0 5n
.tran 1u 200u
.meas tran v FIND V(o) AT=20u
```

The exact value is 0.86466 mV. The deck gives 0.86177 mV. With `.tran 1u 200u 0 .1u` it
gives 0.86467 mV. [#155](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/155) plans an
estimate of the error.

**A jump at time zero needs `TMAX` too.** The first step is one `TSTEP`, also for a large
signal. This matters after a `PULSE` edge without a duration at time zero, and after `UIC` in
a circuit that the [startup checks](#integration-methods) do not cover, such as one with a
diode, transistor or controlled source. After later edges the steps are shorter. This RC circuit
has a time constant of 1 µs.

```spice
V1 a 0 PULSE(0 1 0 0 0 1 2)
R1 a o 1k
C1 o 0 1n
.tran 1u 10u
.meas tran v FIND V(o) AT=1u
```

The exact value is 0.63212 V. The deck gives 0.50000 V. With `.tran 1u 10u 0 1n` it gives
0.63212 V. A `TSTEP` of 10 ns gives 0.63210 V.

**Large signals use many steps.** A node that rings with an amplitude of 1 V needs about
5,000 steps for each cycle, so this circuit reaches the limit of 100,000 steps after about 19
cycles, at 118 µs. `TMAX` does not help there, because it cannot make steps longer. Raise
the limit with [`--tran-max-steps`](#transient-and-spectral-analyses) or run a shorter time.

```spice
I1 0 o PULSE(0 1m 0 1u 1u 1 2)
L1 o 0 1m
C1 o 0 1n
.tran 1u 200u
```

#### Initial conditions

Netlist `.TRAN` starts from the time-zero operating point by default.
Capacitors are open, inductors are shorted, and the solver retains the
branch currents, junction charges and switch bias for the first step.
Independent sources use their time-zero waveforms even if a different
`DC` value is specified. A pulse rising instantaneously at zero starts
at the pre-edge level. Ordinary `.TRAN` ignores device `IC=` values.

The trailing `UIC` flag starts with the specified storage conditions.
Use `C1 a b 1u IC=-2` for an initial V(a,b) of −2 V or
`L1 a b 10m IC=200m` for 200 mA flowing from a to b. Both accept signed
[parameter expressions](spice-core/tests/parser_passive_initial_conditions.rs)
and default to zero. The initial solve enforces these conditions while
computing the other [time-zero voltages](spice-core/tests/integration_transient_initial_conditions.rs).
Consistent loops of capacitor constraints are allowed. Conflicting voltage
constraints cause an error. An ideal E, named H or voltage-output B source
with live references can impose the voltage across a storage element. At
startup, [current feedback](spice-core/tests/integration_controlled_startup.rs)
can give the drive a finite resistance. In that case the capacitor can start
at its own voltage and charge through the drive. A separate branch monitoring
the current leaves the voltage constraint intact. For a loop with a controlled
drive and possible [indirect feedback](spice-core/tests/integration_startup_feedback.rs),
the engine checks whether the initial linearized network can sustain a change in
terminal voltage. This check runs once per ambiguous constraint before the
initial bias iterations.

Use a top-level [node assignment](spice-core/tests/parser_initial_voltages.rs)
such as `.IC V(out)=3 V(ref)={bias}` to set one or more starting voltages.
Names are case-insensitive, and the last assignment to a node wins.
Use a scoped name such as `V(X2.internal)` to address a subcircuit node.
Unknown or ambiguous names, nonzero ground and differential probes are
rejected. The [startup mode](spice-core/tests/integration_initial_voltages.rs)
determines where the assigned values apply.

- Ordinary `.TRAN` holds the named nodes at their specified voltages
  during the initial operating-point solve. The first step releases them.
  A separate `.OP` analysis ignores these assignments.
- With `UIC`, each capacitor starts with the assigned voltage difference
  across its terminals. Unassigned nodes count as zero, even if driven by
  a voltage source. An explicit capacitor `IC=` takes precedence, including
  `IC=0`. Inductor currents still use `IC=` or zero.
- With `UIC`, [semiconductor junctions](spice-core/tests/integration_initial_junction_voltages.rs)
  start with charge computed from the assigned terminal differences. An
  ideal voltage constraint fixes the voltage across the terminals it links.
  For a diode with series resistance,
  the assignment sets the internal junction voltage. A 1 mA drive through
  500 Ω adds 0.5 V to that voltage at the device terminals. Without `UIC`
  the [initial diode charge](spice-core/tests/integration_transient_prebias_diode.rs)
  comes from the static junction solution.

If a voltage step and the initial junction voltages form a conflicting loop,
the solver balances total charge at each floating group of terminals. Nodes
linked by ideal voltage sources or capacitor voltage constraints can exchange
charge. The solver enforces the signed sum of the nonlinear junction charges
in the initial bias iterations. Discrete capacitor voltages remain hard
constraints, including `IC=0`. This can [differ from ngspice](NGSPICE.md).

In the [charge-sharing example](spice-core/examples/uic_charge_sharing.cir),
a 10 pF gate-drain overlap and a 10 pF drain-body junction start uncharged.
The gate steps to 0.4 V while the body stays grounded. The floating drain
starts at 0.2 V and reaches 0.27613 V after 2 µs. Adding `.IC V(gate)=0.4`
precharges the overlap and makes the drain start at zero.
[Sharing tests](spice-core/tests/integration_uic_charge_sharing.rs) cover
floating groups and reversed device order. [Junction tests](spice-core/tests/integration_uic_junction_sharing.rs)
cover nonlinear charge and prebias.

With `UIC`, a source of more than about 3 V that drives a diode or a base through a
capacitor can stop the run with `transient solve failed`. A transit time (`TT` or `TF`) can
raise this limit. From about 2 V the run can also end with a wrong junction voltage and no
message: with 3 V, 100 pF and `.tran 1n 1u UIC`, a diode reads 0.243 V instead of 0.501 V.
Add a resistor of 10 Ω in series with the capacitor, or omit `UIC`. The first
deck stops. With the resistor in the second deck the run ends.

```spice
V1 a 0 5
C1 a b 100p
D1 b 0 DX
.model DX D(IS=1e-14)
.tran 1n 1u UIC
```

```spice
V1 a 0 5
R1 a c 10
C1 c b 100p
D1 b 0 DX
.model DX D(IS=1e-14)
.tran 1n 1u UIC
```

For netlist behavior, use `AnalysisRequest::Infer`, `AnalysisRequest::TransientDeck`
or `TransientAnalysis::run_window_with_startup` with
`TransientStartup::OperatingPoint` or `TransientStartup::UseInitialConditions`.
The existing `AnalysisRequest::Transient` and `TransientWindow` variants
and `TransientAnalysis::run` and `run_window` retain `TransientStartup::Zero`,
including zero node voltages in the first sample.

#### Fourier reports

Use `FourierAnalysis::try_run` or `try_run_with_signal` for checked results.
The legacy methods return a default result on invalid input. Fourier analysis uses the
latest complete cycles. It joins the samples of a transient trace with straight lines
and integrates each line exactly against the sine and cosine of every harmonic. A pulse
counts in full, however short it is. [Pulses with a duty of 1%, 5% and
25%](spice-core/tests/integration_fourier.rs) agree with their formula within 10⁻⁹ of
their height. Evenly spaced samples of whole cycles use a discrete Fourier transform
instead, which is exact for sine waves.

Phase is relative to the start of the retained cycles. Harmonics are reported only while
the retained samples give each more than two samples per period on average. A rectangular
window is used when the requested window would mix adjacent harmonics. The spacing of the
samples still limits the accuracy of curved waveforms.

`dc_component` is signed. `total_rms` covers the reported AC harmonics and
`signal_rms` includes DC. In a report on a transient run, the DC value is the same as
`.MEAS TRAN ... AVG` over the same cycles. THD is the root sum of squared higher harmonic amplitudes
divided by the fundamental amplitude. The [tests](spice-core/tests/integration_fourier.rs)
include a pure sine and a three-tone signal with 50% THD.

## Output

### Netlist reports

With `AnalysisRequest::Infer` or the command-line runner, pair one `.TRAN`,
`.AC` or single-target `.DC` analysis with one or more matching `.MEAS` or
`.MEASURE` directives. The solver runs once. The CSV output contains `Name,Value` rows in declaration order.
Measurement names must be unique ignoring case. For example, the
[ramp deck](spice-core/examples/ramp_measurements.cir) uses the following forms.

```spice
.MEAS TRAN mean AVG V(a,b)
.MEAS TRAN rms RMS V(a,b)
.MEAS TRAN sample FIND V(b,a) AT=375u
.MEAS TRAN area INTEG V(a,b)
.MEAS TRAN middle AVG V(a,b) FROM=375u TO=750u
```

Transient reports also support `MAX`, `MIN`, `MAX_AT`, `MIN_AT` and `PP`. All
eight statistics accept `FROM` and `TO` in
absolute seconds. Each omitted bound defaults to the corresponding end
of the retained interval. Both endpoints are included and interpolated
linearly between samples. The window must have positive duration and fit
inside the retained interval. In this example, the differential ramp rises
from 0.75 V to 1.5 V during the window, giving a mean of 1.125 V.
`INTEG` computes signed trapezoidal area in volt-seconds.
`FIND` interpolates at an absolute time in seconds within the interval.
Use `V(out)` for a single node or `V(a,b)` for a differential probe.
The session returns
`RunOutput::Measurements` after every request succeeds.

Use `MAX_AT` or `MIN_AT` for the coordinate of an extremum. In the
[gate feedthrough example](spice-core/examples/mos_gate_feedthrough.cir),
`MAX V(gate)` returns 48.507 mV and `MAX_AT V(gate)` returns 100 ns.
The [last matching point](spice-core/tests/integration_measure_extrema.rs)
in sweep order wins an exact tie. Window endpoints participate even if they
fall between recorded samples. On a descending DC plateau, the last point
has the lowest coordinate. AC extrema return the frequency in hertz.

Use [threshold measurements](spice-core/examples/rc_crossings.cir) to record
a crossing time or the value of a second signal at that instant.

```spice
.MEAS TRAN t_rise WHEN V(out)=500m RISE=1
.MEAS TRAN t_fall WHEN V(out)=500m FALL=LAST
.MEAS TRAN sampled FIND V(out) WHEN V(in)=500m RISE=1
```

A `WHEN` condition defaults to the first crossing in either direction.
Choose one of `RISE`, `FALL` or `CROSS` with a positive integer or `LAST`.
In transient reports, optional `TD=100u` starts counting strictly after 100 µs. Time and the
sampled signal use linear interpolation on the same segment of the retained transient.
Reaching a threshold counts once, even if several samples remain on it.
Starting on the threshold or leaving a plateau does not count as an arrival.
Missing edges fail the report. Differential probes work on both sides of
`FIND … WHEN`. See the [measurement tests](spice-core/tests/integration_measure_when.rs).

#### Averages and RMS values

[Transient measurements](spice-core/tests/integration_measurements.rs) weight
each segment by its duration. The average integrates the straight line between
adjacent samples. RMS integrates the square of that line. For a linear ramp
from zero to 1 V these yield 0.5 V and 1/√3 V, regardless of sample spacing.
Use `compute_transient_measurement_value` for timestamped data and
`compute_measurement_value` for equally weighted samples. For multiple nodes
use `MeasureEvaluator::evaluate_transient_with_circuit` to resolve names.
Use `evaluate_dc_with_circuit` or `evaluate_ac_with_circuit` for sweep measurements.
A differential `V(a,b)` retains its sign in DC and transient measurements.
In AC the evaluator subtracts the two complex phasors before computing the
requested magnitude, phase or component.

#### Signed DC and transient currents

Use `I(branch)` to measure amperes flowing into the first terminal of a
named voltage source or inductor. Reverse the terminals of a 0 V sensor
to reverse its reading. The [charge example](spice-core/examples/sensor_charge.cir)
puts a sensor in series with a 1 kΩ load. As the drive rises from 0 to 2 V
in 1 ms, the current reaches 1 mA at 500 µs and delivers 1 µC in total.

```spice
.MEAS TRAN half_v FIND V(in) WHEN I(Vsense)=1m RISE=1
.MEAS TRAN charge_c INTEG I(Vsense)
```

Voltage and current probes can share a `FIND … WHEN` or transient
`TRIG … TARG` request. A DC sweep observes each converged bias in sweep
order, including descending and temperature sweeps. A transient records
only retained samples, including the initial bias or UIC state when
recording starts at zero. With UIC, an inductor starts at its specified
`IC` or zero.

The session saves each requested branch once alongside the voltages.
Use `AnalysisRequest::Infer` for these reports. Standalone `DCSweepResult`
and `TransientResult` contain only voltages and their coordinates. The
[branch types listed for AC](#ac-branch-currents) work in both analyses.
A scalar behavioral voltage source has a signed branch current in DC and
transient reports. A time-only source uses its value at time zero in DC.
The scalar model keeps a 1 µΩ series resistor. In an equivalent circuit
with an ideal source followed by that resistor, measure the current into
the ideal source's positive terminal.

#### Measuring DC and AC sweeps

Both sweep types support the eight statistics, optional `FROM` and `TO` windows,
`FIND … AT`, `WHEN` and `FIND … WHEN`. Averages and RMS weight each interval
by its width on the sweep axis. `INTEG` integrates over that axis. `TD`,
`TRIG` and `TARG` are specific to transient reports. The following examples
come from separate decks.

```spice
.DC Vin 0.5 0.8 0.5m
.MEAS DC threshold_v WHEN V(out)=2.5 FALL=1
.MEAS DC swing_v PP V(out) FROM=0.65 TO=0.72
```

For [DC sweeps](spice-core/tests/integration_measure_dc.rs), coordinates
use the target's units (V, A, Ω or °C). A descending sweep reverses the
sign of `INTEG`. `RISE` and `FALL` follow the order of the samples. Two
explicit bounds select the same interval in either order. Omitted `FROM`
and `TO` default to the first and last samples respectively. A nested sweep
has multiple curves and cannot produce a single measurement report.

```spice
.AC DEC 100 10 1Meg
.MEAS AC cutoff_hz WHEN VDB(out)=-3.01029995664 FALL=1
.MEAS AC phase_rad FIND VP(out) WHEN VDB(out)=-3.01029995664 FALL=1
```

For [AC sweeps](spice-core/tests/integration_measure_ac.rs), `V` and `VM`
give voltage magnitude. `VR` and `VI` give real and imaginary parts. `VDB`
is 20 log₁₀ of the magnitude relative to 1 V. `VP` returns principal phase
in radians without unwrapping. Ordinary AC plot CSV columns use degrees.
A zero phasor makes `VDB` and `VP` undefined and fails the report.
SPICECraft converts each phasor to the requested scalar before interpolating
linearly in hertz, including for logarithmic grids. Increase the sample density
near sharp transitions or a phase wrap.

#### AC branch currents

Use `I` or `IM` for current magnitude in amperes. For signed components,
use `IR` (real) or `II` (imaginary). In ngspice 44.2, a plain `.MEAS AC`
`I` probe corresponds to SPICECraft's `IR`. The phase `IP` is in radians
and `IDB` gives decibels relative to 1 A. Both require nonzero current.
Any of these probes can share a `FIND … WHEN` request with a voltage probe.

Current flows into the first terminal of the named branch. AC reports
can read independent voltage sources, inductors, E sources, H sources with
named controls and stationary behavioral voltage sources. For a scalar
behavioral voltage the constant offset supplies no AC excitation. An
external drive can still send AC current through its 1 µΩ resistance.
Time-only behavioral voltages retain their passive AC equivalent without
a named branch.
Names are case-insensitive and can include a subcircuit path such as
`I(Xstage.Eamp)`. To measure a resistor current, insert a 0 V source
in series and probe its current. An unavailable branch fails the report.

The [series RL example](spice-core/examples/rl_impedance.cir) evaluates
the impedance magnitude at 1 kHz from a 1 V excitation and a measured
current of 8.467 mA.

```spice
.MEAS AC drive_v FIND VM(in) AT=1k
.MEAS AC coil_a FIND IM(L1) AT=1k
.MEAS AC impedance_ohm PARAM='drive_v / coil_a'
```

#### Calculations from measurements

Use `PARAM=` in a DC, AC or transient report to evaluate a scalar expression.
The [series RLC filter](spice-core/examples/rlc_bandwidth.cir) finds both
half-power frequencies, subtracts them to obtain bandwidth and takes their
geometric mean to find the center frequency.

```spice
.MEAS AC low_hz WHEN VDB(out)=-3.01029995664 RISE=1
.MEAS AC high_hz WHEN VDB(out)=-3.01029995664 FALL=1
.MEAS AC bandwidth_hz PARAM='high_hz - low_hz'
.MEAS AC center_hz PARAM='sqrt(low_hz * high_hz)'
.MEAS AC quality_factor PARAM='center_hz / bandwidth_hz'
.MEAS AC ideal_q PARAM='sqrt(inductance / capacitance) / load'
```

Expressions can use earlier results in the same report and global `.PARAM`
values. Names are case insensitive. An earlier result takes precedence over
a global of the same name. Use letters, digits and underscores in names you
want to reference, with a letter or underscore first. The expression can be
bare, enclosed in braces or enclosed in single quotes. For a time or circuit
quantity, measure it first and reference that result. Direct `TIME`, `V(...)`
and `I(...)` references, undefined names, forward references and nonfinite
results fail the report. A failed report emits no partial CSV.

Rust callers can construct a `Measurement::new_param(name, expression, analysis_type)`
request. The [report tests](spice-core/tests/integration_measure_param.rs) cover
sessions with and without source text. Assembled circuits expose the resolved
global values through `Circuit::parameters()`.

#### Transient delays and Fourier reports

A [delay measurement](spice-core/tests/integration_measure_delay.rs) reports
the target time minus the trigger time in seconds.

```spice
.MEAS TRAN propagation TRIG V(in) VAL=500m RISE=1 TARG V(out) VAL=500m RISE=1
.MEAS TRAN width TRIG V(out) VAL=500m RISE=1 TARG V(out) VAL=500m FALL=1
```

Each endpoint counts independently from the start of the saved trace or
its own `TD`. A target can precede the trigger, giving a negative delay.
Specify one edge selector per probe. An omitted `VAL` means 0 V or 0 A.
Either endpoint may instead use `AT=time`, a fixed reference time that
can lie outside the recorded interval.

Use one `.FOUR 1k V(out)` with a `.TRAN` analysis for a Fourier report
instead of measurements. It reports up to ten harmonics of the [latest complete
cycles](#fourier-reports).
The CSV includes peak amplitude, cosine phase in degrees, DC component,
THD in percent, RMS of the reported harmonics and full signal RMS.
[Report tests](spice-core/tests/parser_reports.rs) check differential inputs,
window selection and errors. Explicit Rust plot requests still return the
underlying DC, transient or AC data.

### Selected AC columns

`export::write_ac_probe_csv(&mut writer, &session, &["V(out)", "IR(V1)"])`
and the repeatable CLI option `--ac-probe EXPR` use the same projections as
AC measurements. Use one `.AC` with no other analyses, reports or controls.
Columns follow argument order after frequency in Hz. Use parentheses and
quote each expression in the shell.

| Voltage | Branch current | Quantity and unit |
| --- | --- | --- |
| `V(out)`, `VM(out)` | `I(V1)`, `IM(V1)` | Magnitude in V or A |
| `VR(a,b)`, `VI(a,b)` | `IR(V1)`, `II(V1)` | Real or imaginary component in V or A |
| `VP(out)` | `IP(V1)` | Principal phase in radians |
| `VDB(out)` | `IDB(V1)` | 20 log₁₀ of magnitude relative to 1 V or 1 A |

Any voltage projection can take two nodes. The solver subtracts their
complex voltages before projection. A current needs a named MNA branch
such as a voltage source. Its positive direction runs from the positive
terminal to the negative terminal. Phase and dB are undefined at zero.
The default full CSV still reports node phase in degrees.

Each numeric column uses scientific notation with enough digits to read
back the original `f64`. The writer checks a whole sample before emitting
it, starting with the header and first sample. A later solver or projection
error leaves a prefix. An I/O failure can truncate a row. Only the output
is filtered. Each solve still checks the full system.

### Selected transient columns

`export::write_transient_probe_csv(&mut writer, &session, &["V(out)", "I(V1)", "V(in,out)"])`
and the repeatable [CLI option](README.md#stream-selected-transient-probes)
`--tran-probe EXPR` stream this header followed by accepted samples in time order.

```csv
Time (s),V(out) (V),I(V1) (A),"V(in,out) (V)"
```

Use one `.TRAN` without reports, controls or AC probes. The deck supplies
the startup mode, output window and maximum step. `V(a,b)` means V(a) − V(b).
`I(name)` needs a named branch such as a voltage source or inductor. Its
positive direction enters the first terminal. Scoped names are accepted.
AC projections such as `VM` and `IR` are unavailable in this mode.

The exporter reuses a single row and preserves enough digits to recover
each `f64`. It checks the first sample before writing a header. A later
calculation error leaves only complete earlier rows. An I/O failure can
truncate a row. The CLI exits nonzero on a solver or probe error.

### Transient step statistics

`spicecraft --tran-stats file.cir` streams the ordinary all-node CSV and
writes one space-separated line of counters to standard error. Add
`--tran-probe` to select columns. Both forms require a single transient
analysis without reports or a control block. A later failure can leave a
partial CSV and the work counts up to the failure. Always check the exit
status. A request that fails validation before integration has no counts.

| Field | Meaning |
| --- | --- |
| `attempted` | Full intervals submitted, including retries |
| `accepted` | Committed intervals, including those before the saved window |
| `rejected` | Attempted minus accepted, including a terminal failed trial |
| `startup_rejections` | Rejections caused by the passive startup error estimate |
| `estimate_solves` | Additional private half steps attempted during startup |
| `unavailable_estimates` | Optional estimates that could not be evaluated |
| `startup_at_minimum` | The adaptive startup check accepted its first interval at or below the minimum step without a half-step check on that interval |
| `corner_solves` | Private solves for the rates just after a [source corner](#source-corners) |

The time-zero point adds no steps. Private estimates produce no rows and
do not advance the accepted clock. A minimum-step flag indicates that
the accepted interval went unchecked. It does not quantify voltage error.
Check convergence using the [winding study](benchmarks/passive_mutual.md)
as a guide.

For one transient run without reports or controls, use
`--tran-min-step SECONDS` with or without probes and counters. The
argument is a positive finite decimal number in seconds, for example
`1e-13`. SPICE suffixes such as `0.1p` are only for deck values.
The override must not exceed the request's default lower bound,
`min(TSTEP, max(1 ps, TSTEP / 1000))`. The solver retains the requested
initial step, growth ceiling, explicit maximum, retry limit and step
budget. Event and window boundaries can still clip individual intervals.
An explicit `TMAX` continues to disable passive startup estimation.

In Rust, `session.set_transient_min_step(Some(1e-13))?` applies to
subsequent transient requests, including those used for reports. The
setter validates finite positive seconds and each request checks its
own bound. Read the override with `session.transient_min_step()` and
restore the default with `session.set_transient_min_step(None)?`.

Rust callers can pass a mutable `TransientStepCounts` to
`SimulationSession::visit_transient_with_counts`,
`export::write_transient_csv_with_counts` or
`export::write_transient_probe_csv_with_counts`. Each call resets the
counts and leaves them available after early cancellation or failure.

### Result files

`SimulationSession::export` supports operating points, AC sweeps, transient
traces and [DC sweeps](spice-core/tests/export_raw_sweeps.rs) in CSV and RAW
format. Source, resistance, parameter and temperature sweeps retain their original
order and signed values. [Nested sweeps](spice-core/tests/nested_dc_export.rs)
include both coordinates on each row in directive order, with the first varying fastest.
The RAW axes for `.DC R1` and `.DC TEMP` are
`res-sweep` and `temp-sweep`. CSV also supports DC sensitivity, measurement and Fourier reports, transfer
functions, distortion sweeps, total output noise and pole-zero results. Use `export::write_csv` to
send a `RunOutput` to a Rust writer or `CsvExporter::write_output` to create a file. [CSV files](spice-core/tests/export_csv.rs) retain round-trip numeric
precision and quote headers when needed. Standalone AC columns hold magnitudes
and phases in degrees. The separate combined report uses real and imaginary parts.
[ASCII raw plots](spice-core/tests/export_raw.rs) use a variable table, a single
values section and complex pairs for AC. Both writers validate row dimensions
before opening the destination. A successful export replaces its contents.

## Numerical methods

### Convergence limits

The default DC iteration limit is 200 and the absolute voltage tolerance is 1 µV.
Rust callers can set `newton.max_iterations` and `newton.vntol` on the DC analysis.
Exhausting the iteration budget returns `SpicError::ConvergenceFailed`.

Each solve of a transient step must settle to 1 nV. In a part of the circuit that hardly
connects to ground, such as the winding of a blocking
[bridge rectifier](spice-core/tests/integration_bridge_rectifier.rs), rounding can move
the nodes by more than that in every iteration. If a step does not settle within 200
iterations, it can use an earlier trial, from the 101st on, that no device limits.
Without the part that rounding explains, the next Newton step from there must be below
50 µV at every node. The printed voltages of such nodes contain this rounding. It can
be larger than a small signal there. A small step alone does not show that a nonlinear
[behavioral source](#behavioral-sources) agrees with the voltages, for example at the corner
of `abs(x)`. Every accepted trial must therefore also have the exact value of each such
source, within 1e-9 of the value plus 1 fA, or the voltage tolerance for `V=`. The rounding of
the voltages adds its own small part.

The [diode](spice-core/tests/diode_forward_bias.rs),
[BJT](spice-core/tests/bjt_forward_bias.rs), MOSFET body and JFET gate
junctions limit large forward Newton
steps using the junction thermal voltage and saturation current at the current
temperature. The voltage convergence check includes the difference between
the proposed and limited bias. This preserves resistance terms in the matrix
on early iterations. A converged transistor junction can exceed 1 V. At very
low saturation currents the models combine the saturation current and exponential
in logarithmic form when needed to keep the current and its derivative finite.

A MOSFET or JFET just above its threshold halves its overdrive in each iteration, so two
equal trials there can still be volts from the bias. If the source or drain end of a channel
is within 1 mV of its threshold, the solve therefore follows up to 100 further steps, until
the overdrive at these ends changes by less than 10%. It goes on if a step has no solution or
leaves the trial by more than 10 mV. A bias with a channel at rest there can still be volts
wrong, if rounding hides the current that would move it. Transient steps have no such check,
except after a switch with hysteresis flips.

The [nonlinear solver](spice-core/tests/integration_transient_nonlinear.rs) iterates
diodes, basic MOSFETs, JFETs, BJTs and threshold switches at each trial time, with a
1 nV voltage update tolerance and a 200-iteration budget. The last accepted
reactive state remains fixed during iteration and retries.

### DC recovery searches

A [current-driven MOS1 follower](spice-core/tests/common/mos_follower.cir)
can have a solvable initial matrix followed by a numerically singular
linearization. In this case a DC solve may retry at half independent drive,
then use that bias to solve at full drive. Each extra stage has a limit of
200 iterations. Choosing a lower iteration budget disables recovery. Both
stages must pass the ordinary convergence checks and satisfy signed source
constraints and physical current balance, including the node shunts, to a
scaled tolerance of 1e−8.

This fallback covers built-in positive resistors, independent sources and MOS1
channels without body diodes. It requires a nonzero current drive, distinct
ground-referenced voltage sources and fixed gate and bulk voltages. It
leaves source values intact.

If this retry fails, or ordinary Newton iteration misses any other bias, these
bounded searches follow in this order. They also follow if the first matrix cannot be
solved. In a [long chain of inverters](spice-core/tests/integration_dc_recovery.rs)
all transistors amplify at the usual start, and their gains multiply beyond the
16 digits of the solver.

1. Shunt stepping adds a conductance from every node to ground and lowers it to
   1 pS. It starts at 10 mS, or up to 1 S if that is not enough.
2. Source stepping raises all independent sources from zero.
3. The ordinary iteration runs again and can return a trial that rounding keeps moving.
   The next 100 Newton steps from there move no node voltage by more than 1 mV, and the
   part of the first step that rounding does not explain stays below 50 µV. These steps use
   rounded numbers, so the exact solution can be some distance away, in most tests up to
   3 mV. Where picoamperes or a fraction of a millivolt decide whether a transistor or a
   switch conducts, other nodes can be volts away.
4. Source stepping runs again and starts with all nodes at zero, where no bipolar
   transistor amplifies.
5. With nonlinear [behavioral sources](#behavioral-sources), the ordinary iteration starts
   once more at the voltages of one linear solution of the circuit without them.

A circuit with several solutions, such as a latch, can end in any of them, also in the
unstable one between its two states.

Shunt and source stepping start each stage from the device biases of the last one. A
failed stage is split, up to 60 stages for each. Only a solution of the original
equations is accepted, never one of a modified circuit. Switches with
hysteresis keep their states during a search and settle afterwards. If they
settle in states without an ordinary solution, the searches run once more
there. Every DC sweep point, trial and transient start is recovered by itself.
Its result does not depend on its neighbors, except for the switch states that
a `.DC` sweep carries along. Transient Newton trials and an iteration budget below
200 do not trigger a search, nor does a first matrix that cannot be solved in a circuit
without semiconductors, switches or nonlinear behavioral sources. Biases that converge without help are unchanged.

A recovered bias is also refused if it exists only because of the solver's 1 pS
node shunts. This applies to a node more than 1 kV beyond the sum of all
independent source voltages. If doubling the shunts would move such a node by
more than 1%, in a linear estimate at that bias, the original error is returned.
The usual cause is a current source without a path, such as a transistor stage
with an open supply. A high-voltage node with a resistance to ground well below
10 GΩ passes, unless a high gain amplifies the effect of the shunts on another
node. If a real node is refused, add its leakage resistance.

The check covers recovered biases only. Ordinary Newton iteration can still
return a voltage near I / 1 pS for a current source without a path, for example
1e9 V for 1 mA. Treat such a voltage as a missing connection.

[Recovery tests](spice-core/tests/integration_dc_recovery.rs) bias a
CMOS follower with eight transistors over its input range and an operational
amplifier macromodel with a loop gain above 100,000. ngspice
[gives the same voltages](NGSPICE.md#dc-recovery).

If all searches fail, the original error remains. For
`SpicError::ConvergenceFailed` the CLI adds the node that still moved most in the
last iteration of the failed ordinary solve, the elements connected to it, the
reach of shunt and source stepping, any refused voltage and switches that leave a solved bias. Rust
callers get this text from
`spice_core::analysis::dc::convergence_failure(session.circuit())`. The call repeats
the solve at the nominal DC values, which the text states. After a failed sweep point,
trial or waveform start it can therefore describe another bias than the failed one. It
returns `None` if the circuit has a nominal operating point.

### Loops of voltage sources

When a DC operating point returns `SpicError::SingularMatrix`, the CLI checks
for a loop of ideal independent voltage sources. It also checks for a source
connected from ground to itself when rejecting a deck with no other nodes.
For example, `V1 Out 0 5` and `V2 Out 0 5`
produce the path `0 --[-V1]--> Out --[+V2]--> 0`. A `+` follows a source from
its positive terminal to its negative terminal. A `-` goes the other way.
Equal parallel sources leave the current split undetermined. Conflicting
voltages make the constraints impossible to satisfy. Check polarities,
remove redundant sources or include the actual series impedance.

Rust callers can use
`spice_core::analysis::dc::voltage_source_loop(session.circuit())` after
`SpicError::SingularMatrix`. The helper returns one signed path as a string,
or `None` if it finds no such loop. It uses assembled connections and
scoped names, so the path is independent of sweep values. Controlled
sources, inductors and custom elements are outside this check.

### Residual checks

Real and complex matrix solutions undergo scaled per-equation residual checks
with a relative tolerance of 1e−8. After a failed check, the solver can
recover values imposed by a single matrix coefficient, such as a grounded
voltage source. Both [real](spice-core/tests/integration_dc_refinement.rs) and
[complex](spice-core/tests/integration_ac_refinement.rs) solves can reuse the
LU factorization for up to two iterative refinement steps.
Each solves `A δ = b − Ax` and adds the correction `δ` to the candidate.
The solver repeats the same checks on all original equations before
accepting a corrected solution.

A diode in deep reverse bias, as in
[amplifier macromodels](spice-core/tests/integration_ac_refinement.rs), can leave a node with a current near 1e−200 A. No
relative check of that equation alone can pass, because the solution carries rounding
noise of other equations. The solver therefore makes one last check of the
equations that still fail. Such a residual may not exceed `n ε Σ |a| m`, where n is the
number of equations, ε is 2.2e−16 and m is the largest voltage or current of the
solution, whichever the coefficient `a` multiplies. It may also never exceed 1 pA in a
node equation or 1 pV in a branch equation. The last correction `δ` must be below 1e−6
of each voltage and current, or of `n ε m` where that is larger. An AC equation with its
own source gets no such allowance. A solution that passes the first checks
is never changed by this.

DC and transient solves use the same check with two differences. An equation may have
a source or a linearized device current if that also stays below the limit for the
residual. The last correction may reach `n ε m`, but at most 1 pV or 1 pA, in voltages
and currents too small for the 1e−6 test. Residuals and corrections below 1e−30 A or V
never count here, so smaller results may have no correct digits. AC has no such floor.
DC and transient solves skip this last check if a voltage source, `E` or `H` source or
inductor carries more than 1e6 A, because rounding could then hide errors elsewhere.
Other huge currents and voltages have no such limit. With 1e12 A through a small
resistor, or a high gain on the difference of two voltages above about 1 GV, 64-bit
numbers cannot resolve small voltages elsewhere, with or without this check. `.TF` and `.SENS` use the DC rules. So an extremely small voltage can become 0, but one too large for a 64-bit number is
an error.

### Sparse DC experiment

The opt-in [sparse DC experiment](benchmarks/dc_batch.md) groups up to
eight right-hand sides for a fixed linear source sweep. It checks every
solution against the original equations. Keep the default build for
bitwise comparisons with individual solves, since the sparse library can
round block solves differently on highly connected networks.

### Compiled AC sweeps

A sparse AC sweep with more than one point can compile its matrix layout
once for built-in resistors, capacitors, inductors, disjoint winding pairs,
diodes, BJTs, JFETs, MOS1 devices, independent sources, linear controlled
sources and stationary behavioral sources. At least one device
must contribute a frequency-dependent term.
The default threshold is 100 unknowns
including independent and controlled voltage source currents, inductor
currents and private diode anodes.
The plan retains a constant right-hand side, branch indices and compressed
columns. Each frequency gets its own values and numerical LU. Inductors
keep their signed branch currents at DC, where their `−jωL` diagonal terms
vanish. The solver checks every original equation. At DC or exact cancellation
it factors only the active positions to preserve pivot ordering.

A sweep computes its operating point before compiling the diode stamps.
The zero-frequency stamp retains the junction slope and series resistance.
The plan applies the differential capacitance at the biased junction, behind
the series resistance when a storage model uses a private anode. It preserves
device order when contributions share a matrix entry. A later sweep builds a
fresh plan so edits to bias, model and temperature take effect. See the
[diode sweep measurements](benchmarks/diode_ac.md) for checked phasors and
timings at one and four workers.

The JFET plan uses the two gate-junction capacitances at the sweep bias.
MOS1 uses the gate overlaps and body-junction capacitances. Each physical
branch contributes separately, including when the body and source share
a node. The ordinary and compiled paths use the same small-signal
derivatives. JFETs with internal series resistance and VDMOS do not enter
this plan. See the
[mixed amplifier benchmark](benchmarks/fet_ac.md) for measurements.

The BJT plan keeps three charge derivatives at the operating point.
These are the base-emitter and base-collector capacitances and the
dependence of base-emitter charge on base-collector voltage. At each
frequency it scales these terms separately before accumulating the
collector, base and emitter equations. This preserves the ordinary
stamping order even with tied terminals and overlapping capacitances.
The [common-emitter benchmark](benchmarks/bjt_ac.md) checks collector
gains and signed base and supply currents.

For linear controlled sources, the plan retains the frequency-independent
E, F, G and H contributions. E and H add branch current unknowns. Named F
and H controls can refer to a later voltage branch or inductor. Each new
frequency still solves for the actual control current, including at DC.
Programmatic F and H devices with unnamed resistive sensing use ordinary
stamping. See the [controlled-source comparison](benchmarks/controlled_ac.md).

For stationary behavioral sources the checked AC stamp resolves names and
loads the slopes at the bias once. B voltage sources add a branch current.
B current sources add no unknowns. Time-dependent expressions stay on the
ordinary path, which rejects time mixed with live circuit references.
See the [affine amplifier comparison](benchmarks/behavioral_ac.md).

For [K cards](#mutual-inductance), the plan reserves both `−jωM` entries
of each pair with nonzero mutual inductance. Shared windings and custom
devices use ordinary stamping. Direct edits to inductor
values preserve the stored mutual inductance and also use ordinary stamping
if it differs from `k × √(L1 × L2)`. Reassemble the netlist to recompute it.
The [sparse AC benchmarks](benchmarks/ac_layout.md) show how to reproduce
the timing and workspace measurements.

With the opt-in Cargo feature `experimental-ac-scalar`, a compiled sweep
can substitute directly if each equation can be reduced to one unknown
by repeatedly eliminating known columns. A coupled remainder retains the
standard factorization. The scalar path checks every original equation
and falls back to LU for a lost or unsafe pivot or a failed verification.
Results can differ in the last bits. See the [measured cases and limits](benchmarks/ac_scalar.md).
The default build keeps the existing LU solver.

### Integration methods

`TransientAnalysis::with_method` selects the capacitor and inductor equations,
including mutual inductance. The first step uses backward Euler. Subsequent steps
use trapezoidal integration by default, or the chosen backward Euler or Gear
method. Gear uses variable-step BDF2 and restarts with backward Euler after step
growth above 2×. The first steps after a [source corner](#source-corners) use the
trapezoidal formula instead. The [integration tests](spice-core/tests/integration_methods.rs)
check step-size changes, coupled windings, rejected steps and convergence order.

With `UIC`, a capacitor can force a junction far into conduction. A
[5 V step into a base](spice-core/tests/integration_uic_discharge.rs) through a
capacitor with zero initial voltage starts that junction at 5 V. Its diffusion charge
then drops by a large factor in one step. The trapezoidal rule would continue that
discharge and reverse the charge. The next steps are therefore limited to a 10% change of
the charge of such a junction at its last rate. Where the minimum timestep is longer and
the charge would change by more than 20%, the whole circuit takes a backward Euler step.
It also does so where a step of that length does not converge.
Both rules end once the junction turns off or gains charge. They concern only junctions
with `TT`, `TF` or `TR` that start above 0.1 V in forward bias. The Euler steps also damp
any oscillation elsewhere in the circuit, and other storage that the first step does not
resolve can still ring. The minimum timestep follows the requested output step, so a smaller
output step reduces both effects.

For [single RC and RL circuits](spice-core/tests/integration_uic_passive.rs)
with `UIC`, constant independent drives and no explicit maximum step, the
adaptive controller can shorten the first step before it sees a voltage
change. One DC test measures the resistance seen by the capacitor or inductor,
including the resistor temperature and node shunts. The resulting exponential
has time constant `τ = RC` or `L/R`. Its integration error scales with
`h/τ` for backward Euler and `(h/τ)²` for second-order methods. The controller
targets at most `reltol × τ` for the first step and for backward Euler, or
`sqrt(reltol) × τ` for subsequent trapezoidal or Gear steps. Once the exact
remaining excursion drops to `reltol²` of its initial size, the extra limit
expires. Settled states skip it.

For [several storage elements](spice-core/tests/coupled_startup.rs), the
adaptive UIC controller checks the first Euler interval against two private
Euler half steps. It compares capacitor voltages and signed inductor currents
in the coordinates `sqrt(C) × V` and `sqrt(L) × I`. Twice the norm of the
difference estimates the leading error in the full interval. The scale is
the norm of the larger absolute excursion from the initial state per
coordinate. A precharged, stationary capacitor therefore contributes zero.
If the estimate exceeds `reltol` times that scale the controller restores
the initial history and retries at a smaller step. The private estimates
never reach callbacks. If a half step cannot be solved, the ordinary checked
full step stands. The same 32-retry budget covers solver failures and
startup rejections.

After startup the controller tracks changes in the slopes of these
coordinates. It subtracts the rounding uncertainty of both intervals and
normalizes by the current slope norm, with a floor of `sqrt(reltol)` times
the peak slope norm. This also covers small signals next to a large
constant rail. It uses the larger of this estimate and the ordinary
voltage change to select the next interval.

For a small phase advance `z`, the leading relative phase error on a
uniform grid is approximately `z²/12` for trapezoidal integration and
`z²/3` for Gear. After obtaining two slopes, the controller uses the
observed change as a proxy for `z` and targets a relative phase error
of `reltol²`, applying a two-thirds safety factor to the proposed step.
Growth and shrinkage stay within the configured limits. Backward Euler
keeps the first-order change criterion. This estimate is heuristic on
variable grids and multimode circuits. The
[convergence study](benchmarks/transient.md) reports errors and costs
for each method.

The startup checks apply to native R, L and C elements with constant
independent drives, including negative resistors. Next to a negative resistor
they also run with a single capacitor or inductor. Disjoint pairs of coupled inductors also
qualify when the stored mutual inductance agrees with both live winding
values and remains strictly below perfect coupling in magnitude. The
controller tracks each winding current separately, so nearly cancelling
fluxes cannot hide a fast change in current. The weighted coordinates omit
mutual energy and serve only as step control signals.

The [winding study](benchmarks/passive_mutual.md) covers both signs of
coupling and a shorted secondary. At `|K| = 0.99`, two equally loaded
1 mH windings with 1 kΩ terminations have modes at 10 ns and 1.99 µs.
Near unity, even the default minimum step can be too long. At
`|K| = 0.9999` the fast mode lasts 100 ps, so starting at 20 ns with
a 20 ps minimum leads to about 7.3 mV peak error on a 1 V drive. Reduce
the initial step or set a smaller minimum with `--tran-min-step` or
`timestep_controller.min_timestep`. The [minimum step study](workflows/winding_study#keep-the-original-step-and-extend-the-run)
checks convergence without reducing the later growth ceiling.

Overlapping pairs, ideal coupling, inconsistent winding values, waveform
sources, custom devices, controlled sources and nonlinear devices keep the
usual controller and source events. The single-storage DC estimate skips ideal
voltage clamps, ports without a DC return to ground and unreliable test
solves. The ordinary minimum step can limit accuracy. Fixed grids, disabled
growth, `reltol ≥ 1` and an explicit `max_step` keep the requested startup
policy. The saved window and total accepted step budget are unchanged.

### Steps for sine sources and ramps

An active sine drive limits each interval to 1/16 of a cycle and to
`sqrt(8 × reltol) / hypot(2πf, α)`, where `α` is the damping rate in s⁻¹.
For [undamped sines active at zero](spice-core/tests/integration_sine_startup.rs)
in circuits with energy storage, adaptive startup also caps the first step
at `reltol × min(1 / |2πf|, stop_time)`. Backward Euler samples the drive
at the right endpoint, so a coarse first interval can bias the initial
charge or flux. This extra bound can go below the usual minimum step.
It is skipped if the drive change would lose precision against its bias
or its incremental area would be subnormal. Explicit `max_step`, fixed
grids and disabled growth retain their existing intervals.

For these same adaptive drives at zero delay, a small voltage or current
change across a peak can hide curvature. If the proposed interval spans
a maximum or minimum, the solver checks the linear interpolation error
bound `(2πf)² × left × right / 2` as a fraction of amplitude. Here
`left` and `right` are the times from the extremum to each endpoint.
The solver samples the extremum if the bound exceeds `reltol²` and both
intervals meet the normal minimum step. This smooth split preserves the
integration history.

For [damped sines](spice-core/tests/integration_damped_sine.rs), the controller
also caps the step at `sqrt(reltol) / |α|`, even at zero frequency when the
phase produces a changing voltage or current. Reactive circuits also limit
the step to `sqrt(reltol)` times the visible duration if the run ends before
one decay time. A shorter first step limits the charge or flux error from
backward Euler at startup. These bounds can override the usual
minimum step. They apply from the source delay until the stop time or until
the decaying envelope falls below machine precision relative to its starting
amplitude, with an allowance for the duration of the remaining run.

For [finite PULSE ramps](spice-core/tests/integration_pulse_ramps.rs) in
circuits with energy storage, the controller caps the step at
`sqrt(reltol)` times the visible duration of each rising or falling edge,
subject to the minimum step. The cap applies from the first trial on that
edge, even when the ramp starts at zero or ends beyond the stop time.
Flat parts of the waveform have no ramp cap. Long trains of fast pulses
can require many steps and remain subject to the run's step budget.

### Source corners

At a corner of a `PULSE` or `PWL` source, or where a delayed `SIN` source
starts, the slope changes at once. So do the
currents of capacitors and the voltages of inductors that follow the source.
A trapezoidal step that starts from the old current would alternate around the
new one from step to step. For the [first steps after a
corner](spice-core/tests/integration_source_corners.rs) the solver therefore
estimates the new currents and voltages. It takes two private Euler steps, over
half of the next step and over all of it, and extrapolates them back to the
corner. These first steps use the trapezoidal formula, also in a Gear run, because
BDF2 would mix the slopes on both sides. If an estimate fails, or right after a
jump, the step uses backward Euler. `corner_solves` in the [step
statistics](#transient-step-statistics) counts the private solves. Backward
Euler runs need none.

The sample at a corner still shows the current of the ramp that ends there, so an
integral over the samples has an error of half the step that follows. The solver therefore
starts with a short step. It is at most a tenth of the usual step and a hundredth of the
edge. Here the edge is the shorter of the times to the source points before and after. Each
further step is twice as long as the last, until the usual length is reached. Only the first
three use estimates. After them the trapezoidal formula keeps the charge, and one of the
steps is close to every time constant, so that no current is left to alternate. In a
trapezoidal run, the charge of an edge into a capacitor, read with `.MEAS INTEG`, is within
1%, with or without a series resistance, even if TSTEP is far longer than the edge. A small
rest of up to 0.5% of the peak current can alternate after the edge. If the steps are long,
a window that ends there can include half a step of it. In Gear and backward Euler runs the
charge can be several times too large if the step is far longer than the edge and the time
constant.

Points of a `PWL` source on a straight line are no corners. The total number of corners in
a run sets how much work each gets:

| Corners | Steps after each corner |
| --- | --- |
| Up to 1,000 | A short step, then growing steps. This adds about 10 to 25 steps |
| Up to 25,000 | One short step, then the usual steps |
| More | The usual steps. A capacitor current can alternate as described above |

The solver adds no step to a fixed grid. The estimates also damp fast oscillations that the
source does not drive, but only at corners.

At an [ideal pulse edge](spice-core/tests/integration_transient_jumps.rs),
the sample at the edge carries the new drive. A sample just before the edge
keeps the old drive. It limits spurious charging over the previous interval,
and `.MEAS` finds an edge without a duration there. An edge at time 0 has no such
sample. Each of these samples counts as a step for the step limit. If the step over
the edge fails, the solver tries again from the sample before both. The
separation targets one millionth of the smaller of the initial step and the adjacent
event intervals, subject to floating-point resolution. Integration restarts with
backward Euler after the jump.

### Switching instants

For a circuit with storage and a threshold switch, a trial that changes
the switch resistance can straddle an edge. The solver bisects the
interval before committing device history. The target width is one
millionth of the smaller of the initial step and the first detected
interval, subject to a limit of 16 floating-point spacings at the edge.
An ideal pulse already has a separate left sample. The first step
after the change uses backward Euler. Rejected trials count towards
`--tran-stats` and never appear in the waveform.

In very short steps, the charge of a saturated transistor can give currents whose
rounding keeps the voltages from settling. If such a step fails, the solver tries steps
that are eight times longer each, up to the minimum step or 1 ps, whichever is shorter.
This locates a switching instant that much less exactly, and joins source edges that are
closer together. If the circuit has no solution during a pulse of about 2 ps or less,
the run can pass that pulse without an error.
The first and the last sample keep the requested times.

On adaptive runs without an explicit maximum, the next few intervals
can be shorter than the normal controller minimum. They grow with elapsed
time after the edge, up to the normal minimum or a limit of 512 accepted
intervals. This avoids a large step while a [fast RC load](benchmarks/switch_poles.md)
is still settling. Unchanged passive storage with exactly zero derivatives
can end the recovery immediately. An explicit maximum or a fixed grid
keeps the short Euler step and skips this extended recovery.

With a hold band, the first accepted sample past a limit fixes the new
state, even if the control returns inside the band. In such a circuit the
solver locates crossings without storage too, and samples the turning
points of each `SIN` source. It does not search the sum of several sources
or the right side of a `PWL` jump, which `PULSE` samples exactly.

A switch that changes twice between samples can evade detection. Bound
the maximum step for brief excursions, and check the minimum step when
a new conducting path introduces a fast pole. The [switch study](benchmarks/switch_events.md)
compares charging and discharging traces with an exact RC model.

### Sweep workers

`spicecraft --workers N deck.cir` and
`SimulationSession::set_sweep_workers(N)` accept 1 through 256. Use 1
(the default) for serial execution. Each larger budget creates a reusable
Rayon pool local to that session. An invalid update or failure to start
workers leaves the previous session setting intact. Independent applications
sharing one host should divide their CPU and memory budget across sessions.

In the default standalone build, each sparse LU runs on its calling thread.
That includes any DC bias computed before an AC sweep. This leaves the
global Rayon pool available to the host application. The `parallel-faer`
Cargo feature restores faer's own parallel scheduling, which may initialize
the global pool on the caller and change floating-point order on high-fill
systems. Another crate can also enable `faer/rayon` through Cargo feature
unification. See the [worker checks and measurements](benchmarks/sparse_workers.md).

| Analysis | Work sent to workers | Work kept on the caller |
| --- | --- | --- |
| AC including AC measurement reports | Solve owned complex matrices, extract phasors and signed currents | Generate the grid, compute at most one DC bias, stamp devices in order, evaluate reports |
| Prepared DC parameter sweep | Assemble and solve each parameter trial with its own circuit and device state | Validate the requested parameter and grid, preserve input order and repetitions |
| [Seeded Monte Carlo](#seeded-monte-carlo) with an unchanged prepared session | Assemble a private circuit per job and solve a fresh DC bias per trial | Validate inputs, collect signed voltages and compute statistics in trial order |
| `.STEP TEMP` and explicit temperature grids on an unchanged prepared session | Assemble a private circuit per job and solve DC at each temperature | Validate the complete grid, retain order and repeated temperatures |
| `.DC` sweeps including `.DC TEMP`, resistor sweeps, transients and other analyses | None through this setting | Existing execution and restoration behavior |

Each AC call stamps batches of up to N systems. Parameter and temperature trials use
dynamic scheduling, so a trial can run ahead of an earlier failing input.
The first failure in input order determines the result. No later AC batch
starts after a failure. Collected results and reports require success.
Streaming probes and visitors can expose rows before a later failure.
Check the final result or exit code. A custom AC element may have stamped
later frequencies in the failing batch.

For [compiled AC circuits](#compiled-ac-sweeps), all workers share
one immutable column layout and symbolic analysis. The caller compiles it
before dispatch.
Each frequency has private values and numeric factors. Zero entries can
require a separate active pattern, for example at DC.

For general circuits, each batch position keeps its own sparse solver.
The next batch reuses the symbolic LU analysis at that position when the
matrix dimensions and nonzero locations match. Every frequency still gets
fresh numeric factors and a residual check. For example, eight frequencies
with a fixed sparse pattern require one symbolic analysis in serial or
three with three workers. Both runs perform eight numeric factorizations.
A zero-frequency point can change the pattern when a capacitor drops out.

The worker count sets a pool size. Nested sparse work, concurrent API
calls and the complete result vectors can increase peak memory. Floating-point comparisons should use
physical tolerances, especially for ill-conditioned circuits.

Low-level callers can reuse `analysis::SweepExecutor::new(N)?` with
`ACAnalysis::run_with_executor`, `ParamSweepAnalysis::sweep_step_with_executor`
or `ParamSweepAnalysis::sweep_prepared_with_executor`. The existing methods
remain serial and custom devices retain the original `Element` interface.

## Rust notes

### Incremental AC results

`SimulationSession::visit_ac(request, callback)` delivers each verified
`ACResult` in frequency order on the caller thread. The callback can borrow
local state. Use an explicit `Ac` or `AcPerInterval` request, or call
`AnalysisRequest::infer_from_specs(session.analyses())` to select a deck's
AC sweep. See the [Rust example](spice-core/src/engine.rs) for a low-pass
filter that ends the sweep at the first sample below half power.

Return `Ok(ControlFlow::Continue(()))` for the next point or
`Ok(ControlFlow::Break(()))` to stop successfully. The method returns the
final control flow. The first solver or callback error in sweep order stops
delivery. A break discards the rest of that batch, including any later errors.
Previous callback effects remain visible. For all-or-error results, measurement
reports and exports, use the existing session run methods.

The engine holds the frequency grid (one `f64` per point), solver workspaces
and at most one batch of result rows. A callback that keeps every row will
still use memory proportional to the full trace.

### Incremental transient results

`SimulationSession::visit_transient(request, callback)` borrows one accepted
sample at a time. For authored `.TRAN` windows use
`AnalysisRequest::infer_from_specs(session.analyses())` to preserve startup,
`UIC`, start time and maximum step. Explicit `Transient` and `TransientWindow`
requests retain their synthetic zero start. To choose an integration method
or controller, use `TransientAnalysis::visit_window` directly.

The [Rust example](spice-core/src/engine.rs) stops at the first sample above
a voltage threshold. Each callback receives time in seconds, non-ground
voltages in circuit order and signed branch currents in amperes. Ground has
no voltage slot. Branch keys are ASCII lowercase. There are no solved branch
currents in the synthetic time-zero sample. A deck's operating point or
`UIC` startup provides currents at zero.

Only samples in the requested window reach the callback. Earlier integration,
breakpoint alignment, step retries and accepted-step limits follow the usual
trace path. Return `Ok(ControlFlow::Continue(()))` to proceed,
`Ok(ControlFlow::Break(()))` for successful early termination or an error to
fail. A stop prevents further trials. Previous callback effects remain
visible. This API skips reports and exports. It keeps integration history,
solver state and source events without building a voltage trace. Copy only
the probe values you want to retain.

For [step counts](spice-core/tests/transient_step_counts.rs), pass a mutable
`TransientStepCounts::default()` to `TransientAnalysis::visit_window_with_counts`
immediately before the visitor. It resets the counts on entry. Full intervals
include integration before the saved window and exclude the initial bias.
`attempted` counts all full trials, `accepted` counts committed intervals,
and `rejected()` gives the difference. A callback that cancels or fails still
sees a committed sample. A failed solve before commitment counts as rejected.
`startup_rejections` identifies the subset caused by the passive error check.
`estimate_solves` counts every private half-step solve attempted separately.
An unavailable estimate increments `unavailable_estimates`. `corner_solves`
counts the private solves after [source corners](#source-corners). The counts
remain readable after cancellation and errors.

### Parser and Rust API notes

- `NetlistDocument::initial_voltages` preserves ordered `.IC` assignments.
  `Circuit::set_initial_voltages` replaces them together. An empty list clears
  them and an invalid assignment leaves the previous settings intact.
- `Capacitor::new` and `Inductor::new` initialize the `initial_voltage`
  and `initial_current` fields to `None`. Set these fields explicitly in
  struct literals. Typed decks represent `IC=` with `ComponentPayload::InitializedPassive`
  and retain `UIC` in `AnalysisDirective::TranUic` and `AnalysisSpec::TransientUic`.
- `Resistor::new` initializes `tc1`, `tc2`, `tnom` and `temperature_c`. The
  `value` field remains nominal. Use `effective_resistance()` for the applied
  resistance. Match `ComponentPayload::TemperatureResistor(ResistorSpec)`
  for cards with a model or temperature coefficients.
- `MeasureType::Param` evaluates the scalar formula in `Measurement::expr`.
- `MeasureType::Window` stores an `analysis::measure::WindowStatistic` and
  optional `from` and `to` bounds in the units of the analysis axis.
- `MeasureType::When` holds an `analysis::measure::Crossing` and an optional
  voltage expression. The `Rise` and `Fall` variants return crossing coordinates.
  `MeasureType::Delay` accepts two `analysis::measure::TimingEvent` values.
- The explicit source fallback preserves typed validation errors. Use typed assembly
  directly for native decks. The legacy fallback supports only a subset of syntax.
- Behavioral expressions allow 64 tree levels including leaves, 64 nested syntax levels
  and 4,096 nodes. Call `Expr::check_limits` for constructed expressions. Cloning and
  destruction are iterative. Match on `&expr` when binding owned fields because `Expr`
  implements `Drop`.
- `VoltageSource`, `CurrentSource` and `SourceSignal` literals include
  `disto_f1: Option<(f64, f64)>`. Use `None` when no distortion drive is needed.
  `.DISTO` cards produce `AnalysisDirective::DistoSweep` and
  `AnalysisSpec::DistortionSweep`. The session accepts `AnalysisRequest::DistortionSweep`
  and raw `AnalysisRequest::DistortionLine`.
- `ComponentPayload::ScaledJfet` stores non-unit area and multiplicity.
  `JFETModel` includes `fc`, temperature coefficients and `polarity` with NChannel
  as the default. Use `..JFETModel::default()` to retain nominal values. For a P-channel
  device select `JFETPolarity::PChannel`. Match `SubcircuitBodyKind::Jfet` for
  nested instances. The `DifferentialTransfer` variants of `AnalysisDirective`,
  `AnalysisSpec` and `AnalysisRequest` keep both voltage terminals.
- Match `NestedDcSweep` on `AnalysisDirective`, `AnalysisSpec`, `AnalysisRequest`
  and `RunOutput` for two-target DC sweeps.
- `SubcircuitSpec` literals include `models: Vec<ModelSpec>`. Use
  `Vec::new()` for definitions with no local models, or construct them with
  `SubcircuitSpec::from_body_lines` and set `models` explicitly.
- `NetlistDocument` literals include `temperature_c: Option<f64>`. Use `None`
  for device defaults. Match `SubcircuitBodyKind::Diode` for nested diodes.
- Set `Diode::bv` to `Some(volts)` for breakdown. The defaults are
  `bv: None`, `ibv: 1e-3` and `nbv: None` (use the current `n`).
  Set the fields `cjo`, `vj`, `m`, `fc` and `tt` for junction storage.
  `Element::stamp_transient_operating_point` returns `Result<()>` so a
  failed device iteration can trigger a shorter retry.
- Construct diodes with `Diode::new` or `Diode::with_params`. Source and
  temperature sweep voltage rows contain only non-ground node voltages, in
  node order.
- `MosfetModel` literals include `tnom` and `temperature_c` in °C, both defaulting
  to 27. Use `..MosfetModel::default()` for omitted fields. The `is`, `js`,
  `source_area` and `drain_area` fields control body currents. The assembler
  resolves `cbd`, `cbs`, `cbd_sidewall` and `cbs_sidewall` in farads per device.
  Set `mj` and `mjsw` independently for the two grading coefficients.
- `BJT::ebers_moll` uses the solver's current signs and terminal order.
  It returns collector, base and emitter currents, then the collector-current
  slopes with respect to Vbe at fixed Vbc and Vc at fixed base and emitter.
- `BJTModel` literals include `mje`, `mjc`, `fc`, `eg`, `xti`, `xtb` and `temperature_c`. Prefer
  `..BJTModel::default()` when using the nominal model.
