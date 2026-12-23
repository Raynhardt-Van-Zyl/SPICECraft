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

The sequence below is a proposal. A version advances when its evidence is
available. The [issue tracker](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/31)
links the open work, and each issue lists the parts that are done. This document
describes the design, the order of work and the exit evidence.

## Starting point

The last release is [v0.0.1](https://github.com/Raynhardt-Van-Zyl/SPICECraft/tree/v0.0.1).
`main` is far ahead of it. It provides a Rust library, a CLI, 31 bundled example
decks, a [strict dialect matrix](DIALECT.md) and [comparisons with
ngspice 44.2](NGSPICE.md). The [analysis guide](ANALYSES.md) documents the actual
coverage. All of these checks use chosen circuits. No independent external design
has been migrated yet.

A full review on 23 December 2026 found these limits on `main`:

- Strict import still accepts a few inputs that give wrong voltages, for example
  transmission lines and a net named `GND`. See [v0.0.2](#v002--verified-multicore-baseline).
- The transient step control has no local error estimate for each storage
  element. Small signals need an explicit maximum step.
- Many vendor model cards are refused, for example bipolar RB, RC and RE,
  MOSFET LEVEL above 1 and VDMOS.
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

### v0.0.2 · Verified multicore baseline

[Milestone 1](https://github.com/Raynhardt-Van-Zyl/SPICECraft/milestone/1)

| Work item | Exit evidence |
| --- | --- |
| [#32 Finite pulse ramps](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/32) | Equivalent PULSE and PWL drives agree with the integrated MOS current. The 100 pF fixture ends near 4.16667 V. Cover partial cycles, both edge directions and ideal jumps. |
| [#33 Ordered CPU sweeps](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/33) | Compare serial, two and four workers on linear, nonlinear and sparse circuits. Preserve branch currents, report order, repeated inputs, first failure and custom-device safety. |
| [#34 Reproducible benchmarks](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/34) | Publish timings, spread and validated outputs for small and significant workloads. Report slowdowns. Automate a correctness smoke test. |
| [#35 Sparse cache correctness](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/35) | Alternate real and complex solves, dimensions, structure and coefficients on one solver. Compare every solution to a fresh factorization. |
| [#36 Strict import diagnostics](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/36) | Diagnose unresolved files and models and unsupported electrical parameters. Respect .END. Include location and hierarchy, and refuse misleading results in strict mode. |

**Status, 23 December 2026.** The five work items are on `main`. The version is not
released, because strict import must first refuse or correctly read the inputs
that the review found:

- transmission lines (`T` and `O` cards), whose two ports are not connected
- a net named `GND`, which is not ground yet
- unknown MOSFET instance options, and thresholds of the opposite sign
- the number suffixes `mil` and `a`, and `-x^2`, which is read as `(-x)^2`
- `table()` in expressions
- a resistor with a negative value
- `.OP` beside another analysis, which hides that analysis
- a first line that is a title but reads as a component

Compatibility import must then report every card and field that it ignores.

The benchmark depends on the sweep executor. The cache correction precedes
extended solver lifetimes. Import diagnostics are a prerequisite for
counting an external deck as a successful migration.

### v0.1 · Compiled circuits and sparse solves

[Milestone 2](https://github.com/Raynhardt-Van-Zyl/SPICECraft/milestone/2) · [#37](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/37)

**Status, 23 December 2026.** On `main`: one numeric factorization for linear sweeps of
one DC source and for transfer functions, one shared symbolic analysis for AC
sweeps of supported devices from 100 unknowns, and symbolic and numeric reuse in
linear sparse transient runs.

**Still open.**

- Newton iterations, nested `.DC`, `.NOISE`, `.DISTO`, Monte Carlo and
  parameter or temperature trials build a new matrix and symbolic analysis for
  each solve.
- AC circuits below 100 unknowns use a dense solver without a plan. Measure
  the crossover at 99, 100 and 101 unknowns, then over geometric sizes up to the
  memory limit.
- Reuse counts, fill and peak memory are not visible to users. Report them.
- The public Rust interface contains modules that no analysis uses, result types
  that cannot grow without breaking users, and circuits that cannot move between
  threads. Settle these points before the interface is frozen.

**Exit evidence.** One symbolic analysis per stable pattern, one numeric
factorization for unchanged coefficients across multiple drives, and no
dense materialization on the designated large sparse path. Compare node
and branch solutions, singular failures, invalidation and residuals with the
uncompiled engine. Publish the crossover where compilation pays for itself.

### v0.2 · Nonlinear and transient reliability

[Milestone 3](https://github.com/Raynhardt-Van-Zyl/SPICECraft/milestone/3) · [#38](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/38)

Represent device current, stored charge and their derivatives consistently
across DC, small-signal and transient analysis. Make the differential-algebraic
system explicit. Separate Newton convergence from local time integration
error. Add scaled updates and residual checks, bounded source and conductance
continuation, consistent initialization, predictor and corrector error
estimates, step rejection, event localization and restart policies.

**Status, 23 December 2026.** On `main`: shunt and source stepping with rollback, checks of
every solution against the original equations, located switch thresholds, and
startup from initial conditions, including junction charge.

**Still open, in this order.**

1. Restart the integration at every corner of a source ramp. Without it, a
   capacitor current or an inductor voltage can alternate from step to step.
2. Integrate the saved trace exactly in `.FOUR`, so that short pulses count.
3. Let the user set the limit of 100,000 steps.
4. Estimate the local error of each capacitor charge and inductor flux, and
   reject a step that exceeds it. Take RELTOL, ABSTOL and VNTOL from the deck.
5. Name the elements in loops with inductors and controlled sources, and list
   floating nodes.

**Exit evidence.** Tolerance refinement improves error on analytic RC/RL,
resonant, diode recovery, charge sharing and stiff switching fixtures. A
rejected trial leaves accepted history unchanged. Explain floating nodes,
conflicting ideal constraints and failed convergence with implicated elements,
last residual and attempted recovery.

### v0.3 · Models and netlist compatibility

[Milestone 4](https://github.com/Raynhardt-Van-Zyl/SPICECraft/milestone/4) · [#39](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/39)

Publish a versioned dialect matrix. Define file access roots, size and expansion
limits and cycle errors. Assess compact-model interfaces and licensing before
importing external models.

**Status, 23 December 2026.** On `main`: the dialect matrix, supplied include files, scoped
subcircuit models and parameters, diode breakdown, hysteretic switches, linear
`POLY` sources, and bipolar base charge with leakage and knee currents. A TL07x
amplifier macromodel and a power MOSFET macromodel [agree with
ngspice](NGSPICE.md#dc-recovery).

**Still open, in this order.** Each step makes more ordinary decks usable.

1. Bipolar RB, RC, RE, ITF, XTF and VTF, diode IKF and ISR, MOSFET and JFET RD
   and RS, and instance AREA and M.
2. Nonlinear behavioral sources with derivatives in DC, AC and transient
   analysis, then the VALUE and TABLE forms of `E` and `G`.
3. Power MOSFETs (VDMOS) with gate charge and body diode.
4. `.OPTIONS`, `.NODESET`, `.FUNC`, `.GLOBAL`, EXP and SFFM sources, repeated
   PWL and a PULSE count.
5. `.LIB` sections and conditional cards from supplied texts.
6. Lossless transmission lines.

Beside this work, collect a first set of 20 external decks with their source and
license. Report how many import, run and agree. That shows which missing feature
matters most. LAPLACE sources, lossy lines and MOSFET LEVEL above 1 stay refused
until a named deck needs them.

**Exit evidence.** Flattened and hierarchical equivalents agree. Each device
family has bias, temperature, reverse-operation, small-signal and charge tests
where applicable. Check derivatives independently. Unknown fields affecting
physics have explicit diagnostics. Report import, execution, agreement and
unsupported counts separately.

### v0.4 · Design workflows and analysis

[Milestone 6](https://github.com/Raynhardt-Van-Zyl/SPICECraft/milestone/6) · [#41](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/41)

Run multiple analyses per deck, hierarchical parameter sweeps, corners,
seeded Monte Carlo, sensitivity, noise contributions and optimization.
Provide selected-signal streaming, online measurements, bounded buffers,
cancellation and restartable runs. Keep axes, units, source polarity, seeds,
versions and tolerances in exported results. Add a stable automation
interface for Python or C clients and test schematic-editor exports.

**Status, 23 December 2026.** On `main`: streamed AC and transient output for selected
signals, cancellation, seeded Monte Carlo and parameter steps for operating
points, and three Python studies.

**Still open, first.** Run `.STEP` and Monte Carlo over AC, transient and `.MEAS`
results. A designer needs the spread of a cutoff frequency or a delay.

**Exit evidence.** Reproduce a filter design, a switching supply and an
amplifier yield study from input through plots and pass/fail measurements.
Compare independent CSV and RAW readers. A selected-probe long transient
has bounded working memory. Cancel and resume without duplicated samples.
Seeded trials retain their identities across thread counts.

### v0.5 · Parallel hardware and scale

[Milestone 5](https://github.com/Raynhardt-Van-Zyl/SPICECraft/milestone/5) · [#40](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/40)

Start this work when a named external deck is too slow on one core. Discrete
analog circuits are usually small, so batched trials over AC and transient runs
(v0.4) come first and use the existing workers. Vectorization, GPU and distributed
execution are research and do not block v1.0.

Use measured bottlenecks to select vectorized device batches, sparse
parallelism or independent runs. Compare workstation and server CPUs,
including cache locality and NUMA effects. Prototype accelerator execution
for a named workload with sufficient arithmetic intensity. Profile power or
energy per validated case when telemetry permits.

**Status, 23 December 2026.** Larger parameter and temperature sweeps ran 2.2 to 2.8
times faster with four workers on hosts with a four-CPU quota. A nine-point
temperature sweep was slower. The [block DC
solve](benchmarks/dc_batch.md) and the [triangular AC solve](benchmarks/ac_scalar.md)
are off by default. The [block partition](benchmarks/ac_partitions.md) often cost
more than the ordinary solve and stays in tests. There is no vectorized device
batch, NUMA study or accelerator work yet.

**Exit evidence.** Publish scaling curves, error envelopes, transfer costs,
peak memory and break-even sizes. A candidate for automatic selection must
demonstrate repeatable benefit on held-out decks. Document hardware that
loses performance. Keep opt-in or retire backends that miss their goals.

### v1.0 · Qualified simulation platform

[Milestone 7](https://github.com/Raynhardt-Van-Zyl/SPICECraft/milestone/7) · [#42](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/42)

Target at least 100 independently sourced, license-cleared external decks
across the named workflows. Hold out a subset from tuning. Publish the
corpus inventory, exclusions, native deck hashes, model versions, reference
settings and exact commands. Run independent migration trials and compare
time to first useful result as well as solver throughput.

**Exit evidence.** All fixtures in the declared supported profile pass their
predeclared accuracy checks. Unsupported fixtures produce actionable
diagnostics. Ship versioned APIs and interchange formats, reproducible
packages for supported platforms, fuzzing and dependency reviews, signed
release provenance, examples, migration and rollback guides, a deprecation
policy and a documented support window.

## Measurement and release policy

| Question | How to measure it |
| --- | --- |
| Is the answer correct? | Use analytic circuits, conservation laws, metamorphic tests and [independent ngspice comparisons](NGSPICE.md). Freeze per-observable absolute and relative tolerances before timing. Check phase wrapping, near-zero signals, event times and integrated charge separately. |
| Did parallelism help? | Compare the same build with 1, 2, 4 and available physical cores. Record warmups, repeated medians, spread, wall time, CPU time, peak memory, hardware, quotas, precision and compiler. Report speedup as serial time divided by parallel time, and efficiency as speedup divided by workers. |
| What changed? | Separate parsing, compilation, bias, stamping, factorization, solve, retries and export. Compare against the prior release as well as the current serial path. Track regressions in tiny circuits alongside wins on large ones. |
| Is the result portable? | Compare Linux, macOS and Windows on x86-64 and ARM64 where supported. Preserve sweep order, failure selection and units exactly. Check floating-point results against stated tolerances. |
| Is a backend ready? | Use a dedicated, controlled runner for performance decisions. Initially target at least 2× median throughput on four physical cores for two substantial independent workloads. Any serial regression above 5% needs investigation. These are proposed gates, not measured results. |

GitHub Actions is switched off to avoid cost. Run the [repository
checks](CONTRIBUTING.md) locally for every PR and record the commit and results in
it. Keep correctness checks independent of wall-clock timing. Before each release,
also run the ngspice comparisons, repeat the [benchmarks](benchmarks/README.md)
that the release notes quote and, once they exist, run the fuzz cases.
Every performance PR should link a workload, its accuracy result, a baseline
and a rollback path. Every numerical fix should explain the expected result
and include a failing circuit that becomes a regression test.
