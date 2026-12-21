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
holds live status. This document describes the design and acceptance criteria.

## Starting point

[v0.0.1](https://github.com/Raynhardt-Van-Zyl/SPICECraft/tree/v0.0.1)
provides a Rust library, a CLI, 31 runnable circuit decks, 1,160 regular
tests and 2,772 numerical comparisons across 120 optional ngspice tests.
The [analysis guide](ANALYSES.md) documents actual coverage. These checks
establish a regression baseline, with external design migration still to prove.

Three constraints shape the redesign.

1. **Silent electrical errors are the highest risk.** A missing library, an
   ignored breakdown parameter or the wrong step across a switching edge can
   all produce plausible voltages. Track unsupported behavior as a result
   separate from convergence.
2. **Most of a circuit survives a solve.** Topology, the unknown layout,
   stamp destinations and symbolic factorization can often outlive one
   bias point. In the baseline, matrix creation, branch allocation and
   sparse assembly repeat in analysis loops. Count this work before tuning
   arithmetic.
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

The benchmark depends on the sweep executor. The cache correction precedes
extended solver lifetimes. Import diagnostics are a prerequisite for
counting an external deck as a successful migration.

### v0.1 · Compiled circuits and sparse solves

[Milestone 2](https://github.com/Raynhardt-Van-Zyl/SPICECraft/milestone/2) · [#37](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/37)

Start with linear DC source sweeps and transfer-function drives. Add AC
and then nonlinear and transient plans. Track branch allocation, stamp
counts, symbolic analyses, numeric factorizations, triangular solves, fill
and peak resident memory. Exercise 99, 100 and 101 unknowns around the
initial dense/sparse boundary, then geometric sizes up to memory limits.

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

**Exit evidence.** Tolerance refinement improves error on analytic RC/RL,
resonant, diode recovery, charge sharing and stiff switching fixtures. A
rejected trial leaves accepted history unchanged. Explain floating nodes,
conflicting ideal constraints and failed convergence with implicated elements,
last residual and attempted recovery.

### v0.3 · Model and netlist compatibility

[Milestone 4](https://github.com/Raynhardt-Van-Zyl/SPICECraft/milestone/4) · [#39](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/39)

Publish a versioned dialect matrix. Support scoped libraries, conditional
cards, hierarchical parameters, instance overrides and repeated local model
names. Define file access roots, size and expansion limits and cycle errors.
Qualify diode breakdown, BJT leakage and parasitics, MOS charge and geometry,
switches, behavioral functions and vendor macro-model subsets. Assess
compact-model interfaces and licensing before importing external models.

**Exit evidence.** Flattened and hierarchical equivalents agree. Each device
family has bias, temperature, reverse-operation, small-signal and charge tests
where applicable. Check derivatives independently. Unknown fields affecting
physics have explicit diagnostics. Report import, execution, agreement and
unsupported counts separately.

### v0.4 · Hardware-aware execution

[Milestone 5](https://github.com/Raynhardt-Van-Zyl/SPICECraft/milestone/5) · [#40](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/40)

Use measured bottlenecks to select vectorized device batches, sparse
parallelism or independent runs. Compare workstation and server CPUs,
including cache locality and NUMA effects. Prototype accelerator execution
for a named workload with sufficient arithmetic intensity. Profile power or
energy per validated case when telemetry permits.

**Exit evidence.** Publish scaling curves, error envelopes, transfer costs,
peak memory and break-even sizes. A candidate for automatic selection must
demonstrate repeatable benefit on held-out decks. Document hardware that
loses performance. Keep opt-in or retire backends that miss their goals.

### v0.5 · End-to-end design workflows

[Milestone 6](https://github.com/Raynhardt-Van-Zyl/SPICECraft/milestone/6) · [#41](https://github.com/Raynhardt-Van-Zyl/SPICECraft/issues/41)

Run multiple analyses per deck, hierarchical parameter sweeps, corners,
seeded Monte Carlo, sensitivity, noise contributions and optimization.
Provide selected-signal streaming, online measurements, bounded buffers,
cancellation and restartable runs. Keep axes, units, source polarity, seeds,
versions and tolerances in exported results. Add a stable automation
interface for Python or C clients and test schematic-editor exports.

**Exit evidence.** Reproduce a filter design, a switching supply and an
amplifier yield study from input through plots and pass/fail measurements.
Compare independent CSV and RAW readers. A selected-probe long transient
has bounded working memory. Cancel and resume without duplicated samples.
Seeded trials retain their identities across thread counts.

### v1.0 · Qualified migration and support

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

Run [kernel checks](CONTRIBUTING.md) on every PR. Keep correctness checks
independent of wall-clock timing. Add pinned reference runs, reproducible
benchmark artifacts and fuzz cases to scheduled and release workflows.
Every performance PR should link a workload, its accuracy result, a baseline
and a rollback path. Every numerical fix should explain the expected result
and include a failing circuit that becomes a regression test.
