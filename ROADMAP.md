# SPICECraft roadmap

[Track delivery on GitHub](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/31) · [Milestones](https://github.com/Raynhardt-Van-Zyl/SPICECraft/milestones) · [Released baseline](https://github.com/Raynhardt-Van-Zyl/SPICECraft/releases/tag/v0.0.1)

## What success looks like

An engineer should be able to import a real design, find out which electrical
assumptions the simulator understands, reproduce its operating point and
waveforms, then explore thousands of design alternatives on the available
hardware. Every result should identify the model, solver settings, units and
accuracy checks behind it.

Our first replacement target is **discrete analog design** with SPICE
netlists, starting with ngspice-compatible passive networks, sensors, filters,
amplifiers, switching loads and their bias circuits. A replacement claim must
name a workflow, a model and dialect profile, and the evidence that qualifies
them. Foundry compact models, proprietary dialects, mixed-signal co-simulation
and RF design need their own qualification programs.

The [versions](#versions) below give the order of work. A version is released when
its exit checks can be answered with yes, so there are no dates. The [issue
tracker](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/31) links the open
work. This document describes the design, the order and the exit checks.

## Versions

Correct results and clear errors come first, then features, then speed.

| Version | Theme | What you can do with it | Main issue |
| --- | --- | --- | --- |
| [v0.0.2](#v002--strict-import-and-multicore-baseline) | [Strict import and multicore baseline](https://github.com/Raynhardt-Van-Zyl/SPICECraft/milestone/1) | Get a correctly read circuit or an error that names the card | [#39](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/39) |
| [v0.0.3](#v003--correct-waveforms-and-statistics) | [Correct waveforms and statistics](https://github.com/Raynhardt-Van-Zyl/SPICECraft/milestone/8) | Trust currents after ramps, `.FOUR` and tolerance statistics | [#38](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/38) |
| [v0.1](#v01--transient-error-control) | [Transient error control](https://github.com/Raynhardt-Van-Zyl/SPICECraft/milestone/9) | Get small and large signals right with default settings | [#38](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/38) |
| [v0.2](#v02--clear-answers-for-every-deck) | [Clear answers for every deck](https://github.com/Raynhardt-Van-Zyl/SPICECraft/milestone/10) | Learn which line, element or node caused a failure | [#38](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/38), [#39](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/39) |
| [v0.3](#v03--small-signal-vendor-models) | [Small-signal vendor models](https://github.com/Raynhardt-Van-Zyl/SPICECraft/milestone/11) | Use common vendor cards without edits | [#39](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/39) |
| [v0.4](#v04--everyday-netlists) | [Everyday netlists](https://github.com/Raynhardt-Van-Zyl/SPICECraft/milestone/12) | Run ordinary decks, libraries and KiCad exports | [#39](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/39) |
| [v0.5](#v05--design-studies) | [Design studies](https://github.com/Raynhardt-Van-Zyl/SPICECraft/milestone/13) | See how part tolerances change a gain, a cutoff or a delay | [#41](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/41) |
| [v0.6](#v06--op-amp-and-regulator-macromodels) | [Op amp and regulator macromodels](https://github.com/Raynhardt-Van-Zyl/SPICECraft/milestone/14) | Use manufacturer models with nonlinear sources | [#39](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/39) |
| [v0.7](#v07--power-switching) | [Power switching](https://github.com/Raynhardt-Van-Zyl/SPICECraft/milestone/15) | Read ripple, losses and efficiency of a switching supply | [#39](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/39), [#41](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/41) |
| [v0.8](#v08--faster-repeated-and-nonlinear-solves) | [Faster repeated and nonlinear solves](https://github.com/Raynhardt-Van-Zyl/SPICECraft/milestone/16) | Get the same results sooner | [#37](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/37) |
| [v0.9](#v09--easy-installation-and-automation) | [Easy installation and automation](https://github.com/Raynhardt-Van-Zyl/SPICECraft/milestone/17) | Install without a source build and call it from Python | [#41](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/41) |
| [v1.0](#v10--qualified-simulation-platform) | [Qualified simulation platform](https://github.com/Raynhardt-Van-Zyl/SPICECraft/milestone/7) | Move a named workflow from ngspice with published evidence | [#42](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/42) |
| [Later](#later--parallel-hardware-and-parked-ideas) | [Parallel hardware and parked ideas](https://github.com/Raynhardt-Van-Zyl/SPICECraft/milestone/18) | Nothing is promised here | [#40](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/40) |

The first link goes to the exit checks below, the second to the open issues. v0.2 brings
the first 20 external decks. Their results can change the order of v0.3 to v0.7.

## Starting point

The last release is [v0.0.1](https://github.com/Raynhardt-Van-Zyl/SPICECraft/tree/v0.0.1).
`main` is far ahead of it. It provides a Rust library, a CLI, 31 bundled example
decks, a [strict dialect matrix](DIALECT.md) and [comparisons with
ngspice 44.2](NGSPICE.md). The [analysis guide](ANALYSES.md) documents the actual
coverage. All of these checks use chosen circuits. No independent external design
has been migrated yet.

A full review on 23 December 2026 found these limits on `main`:

- Strict import still accepts a few inputs that give wrong voltages, for example
  transmission lines and a net named `GND`. See [v0.0.2](#v002--strict-import-and-multicore-baseline).
- The transient step control has no local error estimate for each storage
  element. Small signals need an explicit maximum step.
- After a source ramp, a capacitor current or an inductor voltage can alternate
  from step to step, and `.FOUR` can miss a short pulse. See
  [v0.0.3](#v003--correct-waveforms-and-statistics).
- Strict import refuses many vendor model cards, for example bipolar RB, RC and
  RE, MOSFET LEVEL above 1 and VDMOS. The default mode ignores some of these
  fields without a message.
- Behavioral sources must be linear in the circuit voltages and currents.
- Newton iterations in DC and nonlinear transient analysis repeat the symbolic
  factorization.

Three constraints shape the design.

1. **Silent electrical errors are the highest risk.** Strict import must refuse
   every element and field that the simulator does not model. Compatibility
   import must say what it ignores. Track unsupported behavior as a result
   separate from convergence.
2. **Most of a circuit survives a solve.** Topology, the unknown layout, stamp
   destinations and symbolic factorization can often outlive one bias point.
   Linear sweeps of one DC source, linear sparse transient runs, and AC sweeps
   of common devices with 100 or more unknowns already reuse them. Nonlinear
   solves do not yet.
3. **Different work has different dependencies.** Parameter trials and
   biased frequency points are independent. A transient step depends on its
   accepted history. A custom Rust device can use thread-local mutable state.
   These distinctions determine where concurrent execution is sound.

## Target architecture

```mermaid
flowchart TD
  A[Netlist or typed input] --> B[Resolved hierarchy and diagnostics]
  B --> C[Immutable circuit plan]
  C --> D[Analysis graph and resource budget]
  D --> E[Independent trials and frequency points]
  D --> F[Ordered bias and transient history]
  E --> G[Private numeric workspaces]
  F --> G
  G --> H[Device evaluation and sparse assembly]
  H --> I[Factor or update and solve]
  I --> J{Physical and numerical checks}
  J -->|retry within budget| G
  J -->|accept| K[Commit state and emit ordered samples]
  J -->|fail| L[Structured failure and reproduction data]
  K -->|next dependent step| F
  K --> M[Selected probes, reports and streamed output]
```

### Compile and reuse

Parse inputs into a hierarchy with stable source locations, units, parameter
dependencies and explicit model versions. Compile each analysis mode into
an immutable plan. Assign node and branch numbers once, build the union
of structural nonzeros, and bind native device contributions to sparse
numeric slots. Preserve structural zeros across changes of bias and frequency.
Keep a checked general stamping path for external devices with dynamic
footprints. Validate both implementations against the same fixture suite.

| Reusable artifact | Valid while | Rebuild or invalidate when |
| --- | --- | --- |
| Expanded hierarchy and bindings | Definition scopes, dependency graph and topology agree | Library, scope, instance count or topology changes |
| Unknown layout and stamp slots | Device footprints and analysis constraints agree | Branches, startup constraints, mutable circuit access or dynamic footprints change |
| Symbolic sparse factorization | Dimensions, canonical column offsets, row indices, ordering and solver policy agree | The structural key or backend changes |
| Numeric factorization | Coefficients, scaling and pivot policy agree | Temperature, nonlinear bias, frequency or step size alters coefficients |
| Accepted history | A step passes the analysis acceptance checks | A trial is rejected, a discontinuity requires a restart, or a new run begins |

Independent linear source drives can share a factorization with multiple
right-hand sides. An AC sweep can often share a structural layout but
needs fresh numeric values for each frequency. Track every reuse decision
in diagnostics. Verify residuals against the original equations after
scaling, permutation and refinement.

### Schedule work at the right level

- Give a run one CPU and memory budget. Start with serial execution and
  explicit worker counts. Measure task cost, workspace bytes and available
  memory before adding automatic scheduling. Avoid multiplying outer
  trial parallelism by inner factorization threads.
- First parallelize complete parameter trials and independent AC solves.
  Use private mutable state, indexed results and a deterministic choice
  of the earliest failing input. Keep CLI output atomic on failure.
- Once device footprints are known, group homogeneous device equations
  for vectorization. Compare graph coloring with worker-local stamp buffers
  and deterministic merging. Measure contention, fill and memory traffic.
- For large systems, compare ordering and sparse direct methods, block
  partitioning, Schur complements and preconditioned iterative methods.
  Reject a speedup if residual, pivot or convergence quality deteriorates.
- Evaluate GPUs first on repeated, sufficiently large batches. Count packing,
  transfer, synchronization and fallback time. Require a CPU reference and
  explicit precision policy. Keep distributed execution experimental until
  single-host scaling and reproducible task identities are established.
- Keep causal time steps ordered. Parallel-in-time research must demonstrate
  stability, charge conservation and accurate discontinuity handling on
  difficult production decks before it can become a selectable backend.

## Delivery sequence

### v0.0.2 · Strict import and multicore baseline

**Goal.** You can run a deck with `--strict` and get either a correctly read circuit
or an error that names the card. The default mode says what it ignored.

**On `main`.** The first five work items are done:

| Work item | Exit evidence |
| --- | --- |
| [#32 Finite pulse ramps](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/32) | Equivalent PULSE and PWL drives agree with the integrated MOS current. The 100 pF fixture ends near 4.16667 V. Cover partial cycles, both edge directions and ideal jumps. |
| [#33 Ordered CPU sweeps](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/33) | Compare serial, two and four workers on linear, nonlinear and sparse circuits. Preserve branch currents, report order, repeated inputs, first failure and custom-device safety. |
| [#34 Reproducible benchmarks](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/34) | Publish timings, spread and validated outputs for small and significant workloads. Report slowdowns. Automate a correctness smoke test. |
| [#35 Sparse cache correctness](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/35) | Alternate real and complex solves, dimensions, structure and coefficients on one solver. Compare every solution to a fresh factorization. |
| [#36 Strict import diagnostics](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/36) | Diagnose unresolved files and models and unsupported electrical parameters. Respect .END. Include location and hierarchy, and refuse misleading results in strict mode. |

This release also ships all other work on `main` since v0.0.1. The closed milestones
named "Before v0.0.2" hold most of the issues behind it.

**Still open.** Strict import must refuse these inputs or read them correctly:

- transmission lines (`T` and `O` cards), whose two ports are not connected
- `table()` in expressions
- a net named `GND`, which is not ground yet
- unknown MOSFET instance options, and thresholds of the opposite sign
- the number suffixes `mil` and `a`, `-x^2`, which is read as `(-x)^2`, and chains
  such as `2^3^2`
- a resistor with a negative value
- a second analysis card, which hides one of the two analyses
- `.IF` and `.GLOBAL`, which only the default mode still ignores
- a first line that is a title but reads as a component
- nodes in parentheses, such as `R1 (a o) 1k`

The default mode also misreads a deck that starts with a byte order mark.

It must also report every card and field that it ignores. The release
also needs [corrected pages](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/144), a change log, a list of supported devices and a list of known differences
from ngspice 44.2.

**Exit checks.**

- Does every input above have a test deck that gives the correct value or is refused?
- Does each strict refusal name the card and its line, and write no CSV?
- Does the default mode print a message for each ignored card, field and option?
- Do the local checks and the ngspice comparisons pass on the release commit?
- Does the change log list every changed result and every known wrong result that is
  still open?

### v0.0.3 · Correct waveforms and statistics

**Goal.** You can trust currents after source ramps, Fourier results of short pulses
and tolerance statistics, and you can raise the step limit for long runs.

**Work, in this order.**

1. Restart the integration at every corner of a source ramp, also after two PWL points
   at the same time.
2. Integrate the saved trace exactly in `.FOUR`, so that short pulses count.
3. Let the user set the limit of 100,000 steps.
4. Correct unseeded Monte Carlo and the worst case in the Rust interface.
5. Add ordinary, random and damaged decks as a repeatable check.
6. Make the Python studies work with line ends of Windows ([#152](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/152)).
7. Put the [analysis guide](ANALYSES.md) into an order that users can follow.

**Exit checks.**

- Do the ramp decks in [#147](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/147) agree with ngspice 44.2 within limits fixed before
  the run?
- Does a pulse with 1% duty give a DC value of 0.01 and a first harmonic of
  0.019997, both within 0.1%?
- Does an unseeded Monte Carlo run repeat when its returned seed is used?
- Does the ordinary deck set pass, or is each difference listed with its issue?

### v0.1 · Transient error control

**Goal.** You can run a transient analysis with default settings and get small and large
signals right within a stated tolerance.

Represent device current, stored charge and their derivatives consistently
across DC, small-signal and transient analysis. Separate Newton convergence from the
error of the time integration.

**On `main`.** Shunt and source stepping with rollback, checks of every solution
against the original equations, located switch thresholds, and startup from initial
conditions, including junction charge.

**Work, in this order.**

1. Write the design in [#38](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/38).
2. Estimate the local error of each capacitor charge and inductor flux, and reject a
   step that exceeds it.
3. Take RELTOL, ABSTOL and VNTOL from the deck.
4. Catch switch control pulses that are shorter than one step, and define a control
   exactly at the threshold.
5. Publish tolerance sweeps and long charge balance runs.

**Exit checks.**

- Do the millivolt decks in [#155](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/155) meet their error limit, also beside a 400 V
  rail?
- Do the sine, pulse, inverter and converter decks finish within the default step limit?
- Does a tighter RELTOL reduce the error on RC, RL, RLC, diode recovery, charge sharing
  and stiff switching circuits?
- Does a rejected step leave the accepted history unchanged?
- Does the charge balance of a long run stay within its stated limit?

### v0.2 · Clear answers for every deck

**Goal.** You get a result, or a message that names the line, element or node that
stands in the way.

**Work.**

- Name the elements in loops with inductors and controlled sources, list floating nodes,
  and give the last residual after failed convergence.
- Give the file and line in every strict import error.
- Collect 20 external decks with their source and license. Report how many import, run
  and agree.
- Prepare the public Rust interface to grow, and mark modules that no analysis uses as
  deprecated.
- Decide how reverse-biased junctions share voltage and how a UIC start shares charge.
  Both change default results.

**Exit checks.**

- Does a voltage source across an inductor give an error that names both elements?
- Does a circuit with a floating node report that node?
- Does every external deck either agree within limits fixed beforehand, or stop with a
  message that names the cause?
- Has the order of v0.3 to v0.7 been checked against the external deck counts?
- Are all five owner decisions of this version recorded?

### v0.3 · Small-signal vendor models

**Goal.** You can use common vendor cards for diodes, bipolar transistors, JFETs and small
MOSFETs without editing them.

**On `main`.** Diode breakdown, bipolar base charge with leakage and knee currents, and
scoped models and parameters in subcircuits. A TL07x amplifier
macromodel and a power MOSFET macromodel [agree with ngspice](NGSPICE.md#dc-recovery).

**Work.**

- Bipolar RB, RC and RE, then ITF, XTF and VTF.
- Diode IKF and ISR, MOSFET and JFET RD and RS, and AREA and M on cards.
- Flicker noise.
- Decide on signed MOSFET thresholds and on the default values of ngspice.

**Exit checks.**

- Do named vendor cards for an NPN, a PNP, a diode and a JFET run with `--strict` and
  agree with ngspice 44.2?
- Does each device family have bias, temperature, reverse operation, small-signal, charge
  and noise tests where they apply?
- Are derivatives checked independently, and do flat and subcircuit forms agree?

### v0.4 · Everyday netlists

**Goal.** You can run ordinary ngspice decks, vendor library files and KiCad exports with
few or no edits.

**On `main`.** The dialect matrix, supplied include files, hysteretic switches and linear
`POLY` sources.

**Work.**

- Common source forms and node names, EXP and SFFM sources, repeated PWL and a PULSE
  count.
- `.OPTIONS`, `.NODESET`, `.FUNC`, `.GLOBAL` and signal selection.
- `.LIB` sections and conditional cards from supplied texts, with limits on size and
  depth.
- Several analyses in one deck, and RAW output.
- Decide if strict import becomes the default.

`.CONTROL` blocks stay refused with a clear message.

**Exit checks.**

- Does each new form have a supported row and a test deck in the dialect matrix?
- Does one deck with `.OP`, `.AC` and `.TRAN` give all three results?
- Does an independent reader load the RAW file with the same values as the CSV file?
- Do three decks exported from a named KiCad version run without edits?

### v0.5 · Design studies

**Goal.** You can see how part tolerances change a cutoff frequency, a gain or a delay, and
get a repeatable pass or fail yield.

**On `main`.** Streamed AC and transient output for selected signals, cancellation, seeded
Monte Carlo and parameter steps for operating points, and three Python studies.

**Work.**

- Run `.STEP` and Monte Carlo over AC, transient and `.MEAS` results, with tolerances per
  part.
- Corners and AC sensitivity from the command line, on the same workers.
- Write the version, the settings, the seed and a hash of the deck into exported results.
  Show the contribution of each noise source.
- Publish an active filter study and an amplifier yield study.

**Exit checks.**

- Does one command give the spread of a cutoff frequency and of a delay, with a different
  tolerance for each part?
- Are all trials identical with 1, 2 and 4 workers?
- Does every report state the number of failed trials and failed measurements?
- Can both studies be repeated from a clean checkout with one command each?

### v0.6 · Op amp and regulator macromodels

**Goal.** You can use a manufacturer's model of an op amp, comparator, reference or regulator
in your own circuit.

**Work.** Nonlinear behavioral sources with derivatives in DC, AC and transient analysis,
then the VALUE and TABLE forms of `E` and `G`, a correct `table()` and nonlinear `POLY`
sources. Check the license of every model before it enters the repository.

**Exit checks.**

- Do the derivatives agree with an independent difference check?
- Do at least three external macromodels run with `--strict` and meet limits fixed
  beforehand?

### v0.7 · Power switching

**Goal.** You can simulate a MOSFET load switch or a switching supply and read ripple, losses
and efficiency.

**Work.** Power MOSFETs (VDMOS) with gate charge, body diode and temperature, and one
switching supply study from a deck to pass or fail.

**Exit checks.**

- Do on-resistance, gate charge and the body diode agree with ngspice 44.2 within limits
  fixed beforehand?
- Does the supply study finish with default settings?
- Does the energy balance of the converter close within its stated limit?

### v0.8 · Faster repeated and nonlinear solves

**Goal.** You get the same results sooner on ordinary analog circuits, and you can see where
the time goes.

**On `main`.** One numeric factorization for linear sweeps of one DC source and for transfer
functions, one shared symbolic analysis for AC sweeps of supported devices from 100
unknowns, and symbolic and numeric reuse in linear sparse transient runs.

**Work.**

- Keep one symbolic analysis per pattern over all Newton iterations. Then reuse it in nested
  `.DC`, `.NOISE`, `.DISTO`, Monte Carlo, and parameter and temperature trials.
- Measure the crossover between the dense and the compiled AC solve, and move the limit of
  100 unknowns to it. This step can come earlier if a named deck is too slow.
- Report reuse, fill, time and peak memory. Publish the sizes from which reuse pays off.
- Decide which solver experiments to keep.

**Exit checks.**

- Does a report show one symbolic analysis per pattern in nonlinear DC and transient runs?
- Do all comparisons and external decks still meet their unchanged limits?
- Is an AC sweep with 99 unknowns no slower than the same kind of sweep with 100?
- Is no benchmark deck more than 5% slower than in v0.7, or is each such case explained?

### v0.9 · Easy installation and automation

**Goal.** You can install SPICECraft without building it, call it from Python and rely on
written result formats.

**Work.** Packages with licence files and checksums, recorded test runs for each supported
platform, a dependency review, a small Python interface, resumed studies, one optimization
example, and a trial of the interfaces that v1.0 will freeze. No new models or syntax enter
this version.

**Exit checks.**

- Can a clean Windows machine and a clean Linux machine run the RC example without Rust?
- Do Python and the command line give the same values for the same deck?
- Is the review of all dependencies and their licenses recorded?
- Does a stopped and resumed study contain each trial exactly once?
- Does every public interface and format have a version and a stated status?

### v1.0 · Qualified simulation platform

**Goal.** You can move a named discrete analog workflow from ngspice to SPICECraft with
published evidence and a stable interface.

**Work.** Grow the external set to at least 100 decks with recorded licenses, and hold out a
part from tuning. Publish the list of decks, hashes, model versions, reference settings and
exact commands. Run migration trials with people who did not write the program. Freeze the
interfaces. Publish signed packages, a migration guide, a rollback guide, known gaps and a
maintenance policy.

**Exit checks.**

- Do all decks in the declared profile pass limits fixed before the run, including the
  held-out decks?
- Does every other deck stop with a message that names the unsupported part?
- Has at least one other person completed a migration trial with only the published documents?
- Did the public interface stay unchanged since v0.9, except for listed corrections?

### Later · Parallel hardware and parked ideas

These ideas have no version and do not hold up v1.0. An idea moves into a version when a named
external deck needs it.

- **Hardware.** Vectorized device batches, scaling on more CPU types, GPU and distributed runs.
  Start when a named external deck is too slow on one core after v0.8. A candidate for
  automatic selection must show a repeatable benefit on held-out decks.
- **Models and syntax.** Lossless and lossy transmission lines, LAPLACE sources, MOSFET LEVEL
  above 1, the intrinsic channel charge of level 1 MOSFETs, and capacitor and inductor models.

**On `main`.** Independent parameter and temperature trials reached 2.2 to 2.8 times the serial
speed with four workers in a container. Small sweeps ran slower than with one worker. The [block DC solve](benchmarks/dc_batch.md) and the
[triangular AC solve](benchmarks/ac_scalar.md) are off by default. The [block
partition](benchmarks/ac_partitions.md) often cost more than the ordinary solve and stays in
tests.

## Measurement

| Question | How to measure it |
| --- | --- |
| Is the answer correct? | Use analytic circuits, conservation laws, metamorphic tests and [independent ngspice comparisons](NGSPICE.md). Freeze per-observable absolute and relative tolerances before timing. Check phase wrapping, near-zero signals, event times and integrated charge separately. |
| Did parallelism help? | Compare the same build with 1, 2, 4 and available physical cores. Record warmups, repeated medians, spread, wall time, CPU time, peak memory, hardware, quotas, precision and compiler. Report speedup as serial time divided by parallel time, and efficiency as speedup divided by workers. |
| What changed? | Separate parsing, compilation, bias, stamping, factorization, solve, retries and export. Compare against the prior release as well as the current serial path. Track regressions in tiny circuits alongside wins on large ones. |
| Is the result portable? | Compare Linux, macOS and Windows on x86-64 and ARM64 where supported. Preserve sweep order, failure selection and units exactly. Check floating-point results against stated tolerances. |
| Is a backend ready? | Use a dedicated, controlled runner for performance decisions. Initially target at least 2× median throughput on four physical cores for two substantial independent workloads. Any serial regression above 5% needs investigation. These are proposed gates, not measured results. |

GitHub Actions is switched off to avoid cost. Run the [repository
checks](CONTRIBUTING.md) locally for every pull request and record the commit and the results
in it. Keep correctness checks independent of timing. A pull request about speed links a
workload, its accuracy result, a baseline and a way back. A numerical fix explains the expected
result and adds the failing circuit as a test. ngspice 44.2 is a reference, not the truth. Explain
a difference with a hand calculation or a conservation law.

## Release policy

- **When.** A version is released when all its exit checks can be answered with yes. If one
  feature is late, it moves to the next version. A fix for a wrong result in strict mode does not
  move past the version that promises it.
- **Checks.** Run `scripts/check.sh`, the ngspice 44.2 comparisons and the benchmark smoke tests on
  the release commit, from a clean clone. Record the commit, the platform and the totals. From
  v0.3, repeat the report on external decks. No deck that agreed before may be lost.
- **Change log.** A pull request that changes a result, an option, a format or the Rust interface
  adds a line to CHANGELOG.md. The release notes list all changed results and all known wrong
  results that are still open.
- **Fixes.** Before v1.0, only the newest version gets fixes, in a small version such as v0.1.1.
- **Removal.** Before v1.0, a public function is marked as deprecated in one version and removed in
  a later one.
- **Approval.** The owner approves every version number, tag, release, changed default and removal.
