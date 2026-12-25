mod control;
mod measurements;
mod output;
mod reports;
mod request;
mod temperature;
#[cfg(test)]
mod tests;
mod values;

pub use crate::analysis::{ACSweepMode, WindowType};
pub use control::{ControlCommandKind, ControlCommandView, ControlPlan};
pub use measurements::{
    compute_measurement_value, compute_transient_measurement_value, TransientMeasurementKind,
    TransientMeasurementRequest, TransientMeasurementResult,
};
pub use output::{ExportFormat, ExportRequest, ExportSummary, ParameterSweepKind, RunOutput};
pub use request::AnalysisRequest;
pub use values::{
    ac_sweep_mode, default_output_node, error_category, largest_power_of_two, named_complex_values,
    named_real_series, named_real_values, node_names, points_from_step, real_node_value,
    sampled_indices, sorted_complex_branch_currents, sweep_mode_name, transient_node_trace,
    NamedComplexValue, NamedRealValue, RunErrorCategory,
};

use crate::{
    analysis::{
        measure::BranchTraces, transient::DEFAULT_MAX_STEPS, ACAnalysis, ACResult, DCAnalysis,
        DCSweepAnalysis, DistortionAnalysis, FourierAnalysis, MonteCarloAnalysis, NoiseAnalysis,
        ParamSweepAnalysis, PoleZeroAnalysis, SeededMonteCarloResult, SensitivityAnalysis,
        SweepExecutor, TransferFunctionAnalysis, TransientAnalysis, TransientResult,
        TransientSample, TransientStartup, TransientStepCounts, WorstCaseAnalysis,
    },
    circuit::Circuit,
    export::{CsvExporter, RawFileWriter},
    netlist::{assemble_document, AnalysisSpec, AssemblyResult, NetlistDocument, PreparedNetlist},
    parser::{
        locate_refusal, parse_prepared_netlist_named, parse_prepared_netlist_strict,
        parse_prepared_netlist_strict_with_includes, ControlBlock, IncludeSources, ParsedNetlist,
    },
    Result, SpicError,
};

use std::ops::ControlFlow;

pub struct SimulationSession {
    circuit: Circuit,
    analyses: Vec<AnalysisSpec>,
    control_block: Option<ControlBlock>,
    prepared_origin: Option<PreparedOrigin>,
    sweep_executor: SweepExecutor,
    transient_min_step: Option<f64>,
    transient_max_steps: Option<usize>,
}

struct PreparedOrigin {
    netlist: PreparedNetlist,
    circuit_matches: bool,
}

impl SimulationSession {
    pub fn from_netlist(netlist_text: &str) -> Result<Self> {
        Self::from_netlist_named(netlist_text, "")
    }

    /// Like [`Self::from_netlist`], and start each error of the import with
    /// the name of the source and the line. Pass a display path or a label.
    pub fn from_netlist_named(netlist_text: &str, source_name: &str) -> Result<Self> {
        parse_prepared_netlist_named(netlist_text, source_name)
            .and_then(Self::from_prepared)
            .map_err(|error| locate_refusal(netlist_text, source_name, error))
    }

    /// Apply [strict input checks](crate::parser::parse_prepared_netlist_strict)
    /// before assembly. Pass a display path or a label such as `<stdin>`.
    pub fn from_netlist_strict(netlist_text: &str, source_name: &str) -> Result<Self> {
        Self::from_prepared(parse_prepared_netlist_strict(netlist_text, source_name)?)
    }

    /// Apply the strict checks to a deck with [named include texts](IncludeSources).
    pub fn from_netlist_strict_with_includes(
        netlist_text: &str,
        source_name: &str,
        includes: &IncludeSources,
    ) -> Result<Self> {
        Self::from_prepared(parse_prepared_netlist_strict_with_includes(
            netlist_text,
            source_name,
            includes,
        )?)
    }

    /// Keeps the typed netlist so parameter sweeps can assemble independent DC trials.
    pub fn from_prepared(prepared: PreparedNetlist) -> Result<Self> {
        let mut session = Self::from_assembly(prepared.assemble()?);
        session.prepared_origin = Some(PreparedOrigin {
            netlist: prepared,
            circuit_matches: true,
        });
        Ok(session)
    }

    pub fn from_document(document: &NetlistDocument) -> Result<Self> {
        Ok(Self::from_assembly(assemble_document(document)?))
    }

    fn from_assembly(assembly: AssemblyResult) -> Self {
        Self {
            control_block: assembly.control_block,
            ..Self::new(assembly.circuit, assembly.analyses)
        }
    }

    pub fn from_parsed(parsed_netlist: ParsedNetlist) -> Result<Self> {
        Ok(Self {
            circuit: parsed_netlist.circuit,
            analyses: parsed_netlist
                .analyses
                .into_iter()
                .map(AnalysisSpec::from)
                .collect(),
            control_block: parsed_netlist.control_block,
            prepared_origin: None,
            sweep_executor: SweepExecutor::default(),
            transient_min_step: None,
            transient_max_steps: None,
        })
    }

    pub fn new(circuit: Circuit, analyses: Vec<AnalysisSpec>) -> Self {
        Self {
            circuit,
            analyses,
            control_block: None,
            prepared_origin: None,
            sweep_executor: SweepExecutor::default(),
            transient_min_step: None,
            transient_max_steps: None,
        }
    }

    /// Set the worker count for AC solves, prepared parameter trials,
    /// temperature steps and [seeded Monte Carlo](Self::run_seeded_monte_carlo).
    /// Temperature steps can use private circuits for an unchanged prepared
    /// session with multiple points. Other sessions use the live circuit.
    ///
    /// Sessions start with a single worker on the calling thread. Changing
    /// this setting leaves the circuit and prepared netlist intact. Other
    /// analyses keep their existing execution order. If pool creation fails,
    /// the previous executor remains available.
    pub fn set_sweep_workers(&mut self, workers: usize) -> Result<()> {
        if workers != self.sweep_workers() {
            self.sweep_executor = SweepExecutor::new(workers)?;
        }
        Ok(())
    }

    /// Return the current sweep worker count.
    pub fn sweep_workers(&self) -> usize {
        self.sweep_executor.workers()
    }

    /// Lower the minimum integration step for this session's transient runs.
    ///
    /// Supply finite positive seconds, or `None` to restore the default.
    /// Invalid values leave the setting unchanged. Each transient request,
    /// including those used to compute reports, checks the override against
    /// its own default minimum and fails if the override would raise it.
    ///
    /// This preserves the requested initial step, growth ceiling and explicit
    /// maximum. A window boundary or event can still clip an interval below
    /// the minimum. Non-transient analyses are unaffected.
    pub fn set_transient_min_step(&mut self, seconds: Option<f64>) -> Result<()> {
        if seconds.is_some_and(|value| !value.is_finite() || value <= 0.) {
            return Err(SpicError::Analysis(
                "transient minimum step must be finite and positive".into(),
            ));
        }
        self.transient_min_step = seconds;
        Ok(())
    }

    /// Return the override in seconds, or `None` for the per-request default.
    pub fn transient_min_step(&self) -> Option<f64> {
        self.transient_min_step
    }

    /// Set the number of accepted steps after which this session's transient
    /// runs stop with an error. `None` restores the default of 100,000. Zero
    /// is refused and leaves the setting unchanged.
    ///
    /// The limit applies to each transient request, including those used to
    /// compute reports. It also bounds the source events of the run. A run that
    /// returns its whole trace keeps every step in memory. Use
    /// [`Self::visit_transient`] to keep only the values that you need.
    pub fn set_transient_max_steps(&mut self, steps: Option<usize>) -> Result<()> {
        if steps == Some(0) {
            return Err(SpicError::Analysis(
                "transient step limit must be at least 1".into(),
            ));
        }
        self.transient_max_steps = steps;
        Ok(())
    }

    /// Return the limit of accepted steps for transient runs.
    pub fn transient_max_steps(&self) -> usize {
        self.transient_max_steps.unwrap_or(DEFAULT_MAX_STEPS)
    }

    /// Run an analysis from zero with zero initial charge under the step limit.
    fn run_transient(&self, stop: f64, step: f64) -> Result<TransientResult> {
        let limit = self.transient_max_steps();
        self.transient_analysis(stop, step)?.run_window_recording(
            &self.circuit,
            0.,
            None,
            TransientStartup::Zero,
            limit,
            |_| Ok(()),
        )
    }

    fn transient_analysis(&self, stop: f64, step: f64) -> Result<TransientAnalysis> {
        let mut analysis = TransientAnalysis::new(stop, step);
        if let Some(minimum) = self.transient_min_step {
            let default = analysis.timestep_controller.min_timestep;
            if minimum > default {
                return Err(SpicError::Analysis(format!(
                    "transient minimum step {minimum:e} s exceeds the default {default:e} s for a requested step of {step:e} s. Lower --tran-min-step (in Rust SimulationSession::set_transient_min_step)"
                )));
            }
            analysis.timestep_controller.min_timestep = minimum;
        }
        Ok(analysis)
    }

    /// Run [seeded DC trials](MonteCarloAnalysis::run_seeded) in trial order.
    ///
    /// A session built with `from_netlist`, `from_netlist_strict` or
    /// `from_prepared` can assemble private trials on its sweep workers.
    /// Calling [`Self::circuit_mut`] permanently disables this optimization,
    /// even without an edit. Other sessions and custom devices run serially
    /// on the caller's circuit. The unseeded Monte Carlo request stays serial.
    pub fn run_seeded_monte_carlo(
        &mut self,
        analysis: &MonteCarloAnalysis,
        output_node: &str,
        limit: Option<f64>,
        seed: u64,
    ) -> Result<SeededMonteCarloResult> {
        let (circuit, parallel) = self.private_trial_inputs();
        analysis
            .run_seeded_with_executor(circuit, output_node, limit, seed, parallel)
            .map_err(|error| {
                // The study is not on a card, but the device at fault is. A
                // wrong trial value comes from the tolerance, not from the device.
                if error.to_string().contains("trial value") {
                    error
                } else {
                    self.locate_run(None, error)
                }
            })
    }

    // Private trials may rebuild only the exact circuit the session owns.
    // Keep the live circuit on the caller for validation and serial fallback.
    fn private_trial_inputs(
        &mut self,
    ) -> (&mut Circuit, Option<(&NetlistDocument, &SweepExecutor)>) {
        let parallel = self
            .prepared_origin
            .as_ref()
            .filter(|origin| origin.circuit_matches && self.sweep_workers() > 1)
            .map(|origin| (origin.netlist.document(), &self.sweep_executor));
        (&mut self.circuit, parallel)
    }

    pub fn circuit(&self) -> &Circuit {
        &self.circuit
    }

    /// Mutable access invalidates the prepared parameter sweep origin and
    /// makes temperature steps and seeded Monte Carlo use the live circuit serially.
    pub fn circuit_mut(&mut self) -> &mut Circuit {
        if let Some(origin) = &mut self.prepared_origin {
            origin.circuit_matches = false;
        }
        &mut self.circuit
    }

    pub fn analyses(&self) -> &[AnalysisSpec] {
        &self.analyses
    }

    // A prepared deck can retain a malformed .AC or .TRAN diagnostic
    // outside the parsed specs. Check it before inferring an analysis from
    // those specs. Step and report directives have their own checks.
    pub(crate) fn validate_inferred_analysis(&self) -> Result<()> {
        if let Some(origin) = &self.prepared_origin {
            origin.netlist.validate_inferred_analysis()?;
        }
        Ok(())
    }

    pub fn control_block(&self) -> Option<&ControlBlock> {
        self.control_block.as_ref()
    }

    pub fn control_plan(&self) -> Option<ControlPlan> {
        self.control_block.as_ref().map(ControlPlan::from_block)
    }

    fn prepared_for_parameter_sweep(&self) -> Result<&PreparedNetlist> {
        let origin = self.prepared_origin.as_ref().ok_or_else(|| {
            SpicError::Analysis("parameter sweep requires a prepared netlist".into())
        })?;
        if !origin.circuit_matches {
            return Err(SpicError::Analysis(
                "parameter sweep requires rebuilding the prepared netlist after mutable circuit access"
                    .into(),
            ));
        }
        Ok(&origin.netlist)
    }

    fn infer_parameter_sweep(&self) -> Result<Option<RunOutput>> {
        let Some(origin) = &self.prepared_origin else {
            if self.analyses.iter().any(is_authored_parameter_step) {
                return Err(SpicError::Analysis(
                    "parameter sweep requires a prepared netlist".into(),
                ));
            }
            return Ok(None);
        };
        let Some(step) = origin.netlist.parameter_step()? else {
            self.validate_inferred_analysis()?;
            return Ok(None);
        };
        let prepared = self.prepared_for_parameter_sweep()?;
        if self
            .analyses
            .iter()
            .any(|spec| !matches!(spec, AnalysisSpec::OperatingPoint | AnalysisSpec::Step(_)))
        {
            return Err(SpicError::Analysis(
                ".STEP PARAM supports DC operating-point analysis only".into(),
            ));
        }
        prepared
            .validate_target(&step.name)
            .map_err(|error| self.locate_step(error))?;
        let result = ParamSweepAnalysis::new().sweep_step_with_executor(
            prepared,
            step,
            &self.sweep_executor,
        )?;
        Ok(Some(RunOutput::ParameterSweep {
            nodes: self.node_names(),
            start: step.start(),
            stop: step.stop(),
            result,
        }))
    }

    /// Process retained transient samples without collecting a waveform.
    ///
    /// Use a `Transient`, `TransientWindow` or `TransientDeck` request. Resolve
    /// a deck with [`AnalysisRequest::infer_from_specs`] to preserve its startup,
    /// window and maximum step. Reports and exports are skipped. Each callback
    /// borrows the accepted state on this thread, including signed currents.
    /// Return `Ok(ControlFlow::Break(()))` to stop or an error to fail. Earlier
    /// callback effects remain visible. No subsequent trial runs after a stop.
    ///
    /// ```
    /// use spice_core::engine::{AnalysisRequest, SimulationSession};
    /// use std::ops::ControlFlow::{Break, Continue};
    ///
    /// let session = SimulationSession::from_netlist(
    ///     "V1 in 0 1\nR1 in out 1k\nC1 out 0 1n\n.tran 10n 5u UIC"
    /// )?;
    /// let out = session.circuit().get_node_index("out").unwrap() - 1;
    /// let mut first = None;
    /// let request = AnalysisRequest::infer_from_specs(session.analyses());
    /// let flow = session.visit_transient(request, |sample| {
    ///     if sample.voltages[out] >= 0.5 {
    ///         first = Some((sample.time, sample.branch_currents["v1"]));
    ///         return Ok(Break(()));
    ///     }
    ///     Ok(Continue(()))
    /// })?;
    /// assert_eq!(flow, Break(()));
    /// let (time, current) = first.unwrap();
    /// assert!((0.68e-6..0.73e-6).contains(&time));
    /// assert!(current < 0.);
    /// # Ok::<_, spice_core::SpicError>(())
    /// ```
    pub fn visit_transient(
        &self,
        request: AnalysisRequest,
        visit: impl FnMut(TransientSample<'_>) -> Result<ControlFlow<()>>,
    ) -> Result<ControlFlow<()>> {
        self.visit_transient_with_counts(request, &mut TransientStepCounts::default(), visit)
    }

    /// Like [`Self::visit_transient`], recording transient work for this call.
    ///
    /// Resets `counts` before validating the request. Counts include intervals
    /// before the saved window and remain available after cancellation or an
    /// error. A committed interval counts even if its callback fails. See
    /// [`TransientStepCounts::startup_at_minimum`] for an indication that the
    /// controller skipped the first accepted step's private error estimate.
    pub fn visit_transient_with_counts(
        &self,
        request: AnalysisRequest,
        counts: &mut TransientStepCounts,
        visit: impl FnMut(TransientSample<'_>) -> Result<ControlFlow<()>>,
    ) -> Result<ControlFlow<()>> {
        *counts = TransientStepCounts::default();
        let run = self.transient_run(&request)?;
        run.analysis.visit_window_limited(
            &self.circuit,
            run.start,
            run.max_step,
            run.startup,
            run.max_steps,
            counts,
            visit,
        )
    }

    /// Visit verified AC points in frequency order without retaining a trace.
    ///
    /// Accepts [`AnalysisRequest::Ac`] and [`AnalysisRequest::AcPerInterval`].
    /// Use [`AnalysisRequest::infer_from_specs`] on [`Self::analyses`] to
    /// select a deck's AC grid. This method does not run reports or exports.
    ///
    /// Each callback runs on the caller thread, even with multiple workers.
    /// Return `Ok(ControlFlow::Continue(()))` to proceed, `Ok(ControlFlow::Break(()))`
    /// to cancel, or an error to fail. A break is returned to the caller.
    /// Already delivered points are observable on later failure or cancellation.
    /// A parallel batch may already have solved up to `workers - 1` further
    /// frequencies. The engine retains the frequency grid and a single batch
    /// of results. Use [`Self::run`] for an all-or-error result.
    ///
    /// Stop at the first sampled frequency below half power for a 1 V drive.
    ///
    /// ```
    /// use spice_core::engine::{AnalysisRequest, SimulationSession};
    /// use std::ops::ControlFlow::{Break, Continue};
    ///
    /// let mut session = SimulationSession::from_netlist(
    ///     "V1 in 0 AC 1\nR1 in out 1k\nC1 out 0 1u\n.AC LIN 1000 1 1000"
    /// )?;
    /// session.set_sweep_workers(4)?;
    /// let output = session.circuit().get_node_index("out").unwrap() - 1;
    /// let request = AnalysisRequest::infer_from_specs(session.analyses());
    /// let mut below = None;
    /// let status = session.visit_ac(request, |point| {
    ///     if point.voltages[output].norm_sqr() < 0.5 {
    ///         below = Some(point.frequency);
    ///         return Ok(Break(()));
    ///     }
    ///     Ok(Continue(()))
    /// })?;
    /// assert_eq!(status, Break(()));
    /// assert_eq!(below, Some(160.0));
    /// # Ok::<_, spice_core::SpicError>(())
    /// ```
    pub fn visit_ac(
        &self,
        request: AnalysisRequest,
        visit: impl FnMut(ACResult) -> Result<ControlFlow<()>>,
    ) -> Result<ControlFlow<()>> {
        let grid = match request {
            AnalysisRequest::Ac {
                start,
                stop,
                points,
                sweep_mode,
            } => ACAnalysis::new(start, stop, points)
                .with_sweep_mode(sweep_mode)
                .frequencies()?,
            AnalysisRequest::AcPerInterval {
                start,
                stop,
                points_per_interval,
                sweep_mode,
            } => ACAnalysis::new(start, stop, points_per_interval)
                .with_sweep_mode(sweep_mode)
                .interval_frequencies()?,
            _ => {
                return Err(SpicError::Analysis(
                    "visit_ac requires an explicit AC request".into(),
                ))
            }
        };
        ACAnalysis::visit_frequencies(&self.circuit, grid, &self.sweep_executor, visit)
    }

    pub fn run(&mut self, request: AnalysisRequest) -> Result<RunOutput> {
        self.run_recording(request, &mut BranchTraces::default())
    }

    fn run_inferred(&mut self) -> Result<RunOutput> {
        if let Some(output) = self.infer_parameter_sweep()? {
            return Ok(output);
        }
        if let Some(output) = self.infer_temperature_sweep()? {
            return Ok(output);
        }
        if let Some(output) = self.infer_report()? {
            return Ok(output);
        }
        let inferred = AnalysisRequest::infer_from_specs(&self.analyses);
        self.run(inferred)
    }

    /// Say which card of the deck a run could not use.
    pub(crate) fn locate(&self, error: SpicError) -> SpicError {
        // A sweep takes the place of the analysis card.
        let analysis = self.step_card().or_else(|| {
            self.analyses.iter().position(|spec| {
                !matches!(spec, AnalysisSpec::Measure(_) | AnalysisSpec::Fourier(_))
            })
        });
        self.locate_run(analysis, error)
    }

    fn locate_run(&self, analysis: Option<usize>, error: SpicError) -> SpicError {
        // A changed circuit can fail where the deck is right.
        match &self.prepared_origin {
            Some(origin) if origin.circuit_matches => origin.netlist.locate_run(analysis, error),
            _ => error,
        }
    }

    /// The last `.STEP` card. If there are more, it is one too many.
    fn step_card(&self) -> Option<usize> {
        let mut specs = self.analyses.iter();
        specs.rposition(|spec| matches!(spec, AnalysisSpec::Step(_)))
    }

    /// Point at the card of a sweep whose request is wrong.
    fn locate_step(&self, error: SpicError) -> SpicError {
        match self.step_card() {
            Some(card) => self.locate_analysis(card, error),
            None => error,
        }
    }

    /// Point at the card of an analysis or a report by its position.
    fn locate_analysis(&self, analysis: usize, error: SpicError) -> SpicError {
        match &self.prepared_origin {
            Some(origin) => origin.netlist.locate_analysis(analysis, error),
            None => error,
        }
    }

    fn run_recording(
        &mut self,
        request: AnalysisRequest,
        currents: &mut BranchTraces,
    ) -> Result<RunOutput> {
        match request {
            AnalysisRequest::Infer => self.run_inferred().map_err(|error| self.locate(error)),
            AnalysisRequest::OperatingPoint => {
                let voltages = DCAnalysis::new().run(&self.circuit)?;
                Ok(RunOutput::OperatingPoint {
                    nodes: self.node_names(),
                    voltages,
                })
            }
            AnalysisRequest::DcSweep {
                source,
                start,
                stop,
                points,
            } => {
                let result = DCSweepAnalysis::new().sweep_1d(
                    &mut self.circuit,
                    &source,
                    start,
                    stop,
                    points,
                )?;
                Ok(RunOutput::DcSweep {
                    nodes: self.node_names(),
                    result,
                })
            }
            AnalysisRequest::DcSweepStep {
                source,
                start,
                stop,
                step,
            } => {
                let analysis = DCSweepAnalysis::new();
                let result = if currents.is_empty() {
                    analysis.sweep_step(&mut self.circuit, &source, start, stop, step)?
                } else {
                    analysis.sweep_step_recording(
                        &mut self.circuit,
                        &source,
                        start,
                        stop,
                        step,
                        |state| currents.record(state),
                    )?
                };
                Ok(RunOutput::DcSweep {
                    nodes: self.node_names(),
                    result,
                })
            }
            AnalysisRequest::NestedDcSweep { inner, outer } => {
                let result = DCSweepAnalysis::new().sweep_2d(&mut self.circuit, &inner, &outer)?;
                Ok(RunOutput::NestedDcSweep {
                    nodes: self.node_names(),
                    result,
                })
            }
            AnalysisRequest::Ac {
                start,
                stop,
                points,
                sweep_mode,
            } => {
                let results = ACAnalysis::new(start, stop, points)
                    .with_sweep_mode(sweep_mode)
                    .run_with_executor(&self.circuit, &self.sweep_executor)?;
                Ok(RunOutput::Ac {
                    nodes: self.node_names(),
                    start,
                    stop,
                    points,
                    sweep_mode,
                    results,
                })
            }
            AnalysisRequest::AcPerInterval {
                start,
                stop,
                points_per_interval,
                sweep_mode,
            } => {
                let results = ACAnalysis::new(start, stop, points_per_interval)
                    .with_sweep_mode(sweep_mode)
                    .run_per_interval_with_executor(&self.circuit, &self.sweep_executor)?;
                Ok(RunOutput::Ac {
                    nodes: self.node_names(),
                    start,
                    stop,
                    points: results.len(),
                    sweep_mode,
                    results,
                })
            }
            AnalysisRequest::Transient { .. }
            | AnalysisRequest::TransientWindow { .. }
            | AnalysisRequest::TransientDeck { .. } => {
                let run = self.transient_run(&request)?;
                let result = run.analysis.run_window_recording(
                    &self.circuit,
                    run.start,
                    run.max_step,
                    run.startup,
                    run.max_steps,
                    |state| currents.record(state),
                )?;
                Ok(RunOutput::Transient {
                    nodes: self.node_names(),
                    time_step: run.analysis.time_step,
                    stop_time: run.analysis.stop_time,
                    result,
                })
            }
            AnalysisRequest::Noise {
                start,
                stop,
                points,
                output_node,
                ref_node,
            } => {
                let results = NoiseAnalysis::new(start, stop, points)
                    .output_node(&output_node)
                    .ref_node(&ref_node)
                    .run(&self.circuit)?;
                Ok(RunOutput::Noise {
                    start,
                    stop,
                    points,
                    output_node,
                    ref_node,
                    results,
                })
            }
            AnalysisRequest::NoiseLine(line) => {
                let directive = crate::parser::NetlistParser::parse_analysis_directive(
                    &line,
                    &Default::default(),
                )?;
                let Some(crate::parser::AnalysisDirective::NoiseSweep(sweep)) = directive else {
                    return Err(SpicError::Parse("expected a .NOISE directive".into()));
                };
                self.run(AnalysisRequest::NoiseSweep(sweep))
            }
            AnalysisRequest::NoiseSweep(sweep) => {
                if sweep.sweep == crate::parser::AcSweep::Logarithmic {
                    return Err(SpicError::Analysis(
                        ".NOISE requires LIN, DEC or OCT".into(),
                    ));
                }
                let results = NoiseAnalysis::new(sweep.start, sweep.stop, sweep.points)
                    .output_node(&sweep.output_node)
                    .ref_node(&sweep.ref_node)
                    .run_sweep(
                        &self.circuit,
                        &sweep.input_source,
                        ac_sweep_mode(sweep.sweep),
                    )?;
                Ok(RunOutput::Noise {
                    start: sweep.start,
                    stop: sweep.stop,
                    points: results.len(),
                    output_node: sweep.output_node,
                    ref_node: sweep.ref_node,
                    results,
                })
            }
            AnalysisRequest::PoleZeroLine(line) => {
                let sweep = crate::analysis::PoleZeroSweep::from_directive(&line)?;
                let result = sweep.run(&self.circuit)?;
                Ok(RunOutput::PoleZero { result })
            }
            AnalysisRequest::PoleZero {
                input_node,
                output_node,
                input_source,
            } => {
                let mut analysis = PoleZeroAnalysis::new();
                if let Some(node) = input_node {
                    analysis = analysis.input_node(&node);
                }
                if let Some(node) = output_node {
                    analysis = analysis.output_node(&node);
                }
                if let Some(source) = input_source {
                    analysis = analysis.input_source(&source);
                }
                let result = analysis.run(&self.circuit)?;
                Ok(RunOutput::PoleZero { result })
            }
            AnalysisRequest::DifferentialTransfer {
                output_positive,
                output_negative,
                input_source,
            } => {
                let result = TransferFunctionAnalysis::new().run_differential(
                    &mut self.circuit,
                    &input_source,
                    &output_positive,
                    &output_negative,
                )?;
                Ok(RunOutput::TransferFunction { result })
            }
            AnalysisRequest::CurrentTransfer {
                output_source,
                input_source,
            } => {
                let result = TransferFunctionAnalysis::new().run_current(
                    &self.circuit,
                    &input_source,
                    &output_source,
                )?;
                Ok(RunOutput::TransferFunction { result })
            }
            AnalysisRequest::TransferFunction {
                input_source,
                output_node,
            } => {
                let result = TransferFunctionAnalysis::new().run(
                    &mut self.circuit,
                    &input_source,
                    &output_node,
                )?;
                Ok(RunOutput::TransferFunction { result })
            }
            AnalysisRequest::SensitivityLine(line) => {
                self.run(request::sensitivity_request(&line)?)
            }
            AnalysisRequest::Sensitivity { output_node } => {
                let result = SensitivityAnalysis::new().run(&mut self.circuit, &output_node)?;
                Ok(RunOutput::Sensitivity { result })
            }
            AnalysisRequest::DifferentialSensitivity {
                output_positive,
                output_negative,
            } => {
                let result = SensitivityAnalysis::new().run_differential(
                    &mut self.circuit,
                    &output_positive,
                    &output_negative,
                )?;
                Ok(RunOutput::Sensitivity { result })
            }
            AnalysisRequest::CurrentSensitivity { output_source } => {
                let result =
                    SensitivityAnalysis::new().run_current(&mut self.circuit, &output_source)?;
                Ok(RunOutput::CurrentSensitivity { result })
            }
            AnalysisRequest::Fourier {
                node,
                time_step,
                stop_time,
                fundamental_frequency,
                num_harmonics,
                window_type,
            } => {
                let node_index = self
                    .circuit
                    .get_node_index(&node)
                    .ok_or_else(|| SpicError::NodeNotFound(node.clone()))?;
                if node_index == 0 {
                    return Err(SpicError::Analysis(
                        "fourier analysis requires a non-ground node".to_string(),
                    ));
                }

                let transient = self.run_transient(stop_time, time_step)?;
                let sample_count = transient.time_points.len();
                let result = FourierAnalysis::new(fundamental_frequency)
                    .num_harmonics(num_harmonics)
                    .window_type(window_type)
                    .signal_name(&format!("V({node})"))
                    .try_run(&transient, node_index - 1)?;
                Ok(RunOutput::Fourier {
                    node,
                    time_step,
                    stop_time,
                    sample_count,
                    result,
                })
            }
            AnalysisRequest::DistortionLine(line) => {
                let directive = crate::parser::NetlistParser::parse_analysis_directive(
                    &line,
                    &Default::default(),
                )?;
                let Some(crate::parser::AnalysisDirective::DistoSweep(sweep)) = directive else {
                    return Err(SpicError::Parse("expected a .DISTO directive".into()));
                };
                self.run(AnalysisRequest::DistortionSweep(sweep))
            }
            AnalysisRequest::DistortionSweep(sweep) => {
                if sweep.sweep == crate::parser::AcSweep::Logarithmic {
                    return Err(SpicError::Analysis(
                        ".DISTO requires LIN, DEC or OCT".into(),
                    ));
                }
                let reference_signal = sweep
                    .reference_signal
                    .unwrap_or_else(|| default_output_node(&self.circuit));
                let results = DistortionAnalysis::new(sweep.start, sweep.stop, sweep.points)
                    .reference_signal(&reference_signal)
                    .run_sweep(&self.circuit, ac_sweep_mode(sweep.sweep))?;
                Ok(RunOutput::Distortion {
                    start: sweep.start,
                    stop: sweep.stop,
                    points: results.len(),
                    reference_signal,
                    results,
                })
            }
            AnalysisRequest::Distortion {
                start,
                stop,
                points,
                reference_signal,
            } => {
                let results = DistortionAnalysis::new(start, stop, points)
                    .reference_signal(&reference_signal)
                    .run(&self.circuit)?;
                Ok(RunOutput::Distortion {
                    start,
                    stop,
                    points,
                    reference_signal,
                    results,
                })
            }
            AnalysisRequest::MonteCarlo {
                output_node,
                runs,
                tolerance,
                limit,
            } => {
                let result = MonteCarloAnalysis::new()
                    .with_runs(runs)
                    .with_tolerance(tolerance)
                    .run(&mut self.circuit, &output_node, limit)?;
                Ok(RunOutput::MonteCarlo { tolerance, result })
            }
            AnalysisRequest::WorstCase {
                output_node,
                tolerance,
            } => {
                let result = WorstCaseAnalysis::new()
                    .with_tolerance(tolerance)
                    .run(&mut self.circuit, &output_node)?;
                Ok(RunOutput::WorstCase { tolerance, result })
            }
            AnalysisRequest::ParameterSweep {
                sweep,
                start,
                stop,
                points,
            } => {
                let analysis = ParamSweepAnalysis::new();
                let result = match sweep {
                    ParameterSweepKind::Source { target } => {
                        analysis.sweep_source(&mut self.circuit, &target, start, stop, points)?
                    }
                    ParameterSweepKind::Temperature => {
                        let (circuit, parallel) = self.private_trial_inputs();
                        analysis.sweep_temperature_grid(
                            circuit,
                            crate::analysis::param_sweep::TemperatureGrid::Fixed {
                                start,
                                end: stop,
                                points,
                            },
                            parallel,
                        )?
                    }
                    ParameterSweepKind::Parameter { target } => analysis
                        .sweep_prepared_with_executor(
                            self.prepared_for_parameter_sweep()?,
                            &target,
                            start,
                            stop,
                            points,
                            &self.sweep_executor,
                        )?,
                };
                Ok(RunOutput::ParameterSweep {
                    nodes: self.node_names(),
                    start,
                    stop,
                    result,
                })
            }
            AnalysisRequest::TransientMeasurements {
                time_step,
                stop_time,
                measurements,
            } => {
                let transient = self.run_transient(stop_time, time_step)?;
                let mut results = Vec::with_capacity(measurements.len());
                for measurement in measurements {
                    if self.circuit.get_node_index(&measurement.node) == Some(0) {
                        return Err(SpicError::Analysis(
                            "measurements require a non-ground node".to_string(),
                        ));
                    }
                    let trace_values = transient_node_trace(
                        &self.circuit,
                        &transient.voltages,
                        &measurement.node,
                    )?;
                    let value = compute_transient_measurement_value(
                        measurement.kind,
                        &transient.time_points,
                        &trace_values,
                    )?;
                    results.push(TransientMeasurementResult {
                        name: measurement.name,
                        kind: measurement.kind,
                        node: measurement.node,
                        value,
                    });
                }
                Ok(RunOutput::TransientMeasurements {
                    time_step,
                    stop_time,
                    results,
                })
            }
        }
    }

    pub fn node_names(&self) -> Vec<String> {
        node_names(&self.circuit)
    }

    pub fn export(&mut self, request: ExportRequest) -> Result<ExportSummary> {
        let output_path = request.output_path;
        let output_format = request.format;
        let output = self.run(request.analysis)?;
        let analysis = output.kind().to_string();

        match (output_format, output) {
            (ExportFormat::Csv, output) => CsvExporter::new(&output_path).write_output(&output),
            (ExportFormat::Raw, RunOutput::OperatingPoint { nodes, voltages }) => {
                RawFileWriter::new(&output_path).write_dc_results(&nodes, &voltages)
            }
            (ExportFormat::Raw, RunOutput::DcSweep { nodes, result }) => {
                RawFileWriter::new(&output_path).write_dc_sweep_results(&nodes, &result)
            }
            (ExportFormat::Raw, RunOutput::NestedDcSweep { nodes, result }) => {
                RawFileWriter::new(&output_path).write_nested_dc_sweep_results(&nodes, &result)
            }
            (ExportFormat::Raw, RunOutput::ParameterSweep { nodes, result, .. }) => {
                RawFileWriter::new(&output_path).write_parameter_sweep_results(&nodes, &result)
            }
            (ExportFormat::Raw, RunOutput::Ac { nodes, results, .. }) => {
                // Move the vectors into the writer's layout without duplicating
                // every complex solution from the sweep.
                let (frequencies, voltages): (Vec<_>, Vec<_>) = results
                    .into_iter()
                    .map(|sample| (sample.frequency, sample.voltages))
                    .unzip();
                RawFileWriter::new(&output_path).write_ac_results(&frequencies, &nodes, &voltages)
            }
            (ExportFormat::Raw, RunOutput::Transient { nodes, result, .. }) => RawFileWriter::new(
                &output_path,
            )
            .write_transient_results(&result.time_points, &nodes, &result.voltages),
            (ExportFormat::Raw, other) => {
                return Err(SpicError::Analysis(format!(
                    "unsupported raw export analysis '{}'",
                    other.kind()
                )));
            }
        }
        .map_err(|err| SpicError::Analysis(err.to_string()))?;

        let bytes = std::fs::metadata(&output_path)
            .map_err(|err| SpicError::Analysis(err.to_string()))?
            .len();

        Ok(ExportSummary {
            analysis,
            format: output_format,
            output_path,
            bytes,
        })
    }
}

fn is_authored_parameter_step(spec: &AnalysisSpec) -> bool {
    let AnalysisSpec::Step(line) = spec else {
        return false;
    };
    let statement = line.split_once(';').map_or(line.as_str(), |(code, _)| code);
    let mut tokens = statement.split_whitespace();
    matches!(
        (tokens.next(), tokens.next()),
        (Some(keyword), Some(kind))
            if keyword.eq_ignore_ascii_case(".STEP") && kind.eq_ignore_ascii_case("PARAM")
    )
}

#[cfg(test)]
mod sweep_eligibility_tests {
    use super::*;
    use crate::parser::parse_prepared_netlist;
    use crate::parser::{parse_netlist_document, parse_netlist_full};

    const DIVIDER: &str =
        ".TITLE Parameter divider\n.PARAM RVAL=1k\nV1 in 0 10\nR1 in out {RVAL}\nR2 out 0 1k\n";
    const PARAMETER_STEP: &str = ".StEp pArAm RVAL 1k 2k 1k ; authored step\n";

    fn explicit_sweep() -> AnalysisRequest {
        AnalysisRequest::ParameterSweep {
            sweep: ParameterSweepKind::Parameter {
                target: "RVAL".into(),
            },
            start: 1_000.0,
            stop: 2_000.0,
            points: 2,
        }
    }

    fn check_operating_point(session: &mut SimulationSession, request: AnalysisRequest) {
        let RunOutput::OperatingPoint { voltages, .. } = session.run(request).unwrap() else {
            panic!("expected an operating point");
        };
        let output = real_node_value(session.circuit(), &voltages, "out").unwrap();
        assert!((output - 5.0).abs() < 1e-8, "expected 5V, got {output}");
    }

    #[test]
    fn worker_budget_preserves_prepared_trials_and_rejects_invalid_updates() {
        let input = parse_prepared_netlist(&format!("{DIVIDER}{PARAMETER_STEP}"))
            .unwrap()
            .without_source_text();
        let mut session = SimulationSession::from_prepared(input).unwrap();
        assert_eq!(session.sweep_workers(), 1);
        for workers in [3, 3, 1, 2] {
            session.set_sweep_workers(workers).unwrap();
            for invalid in [0, SweepExecutor::MAX_WORKERS + 1, usize::MAX] {
                assert!(session.set_sweep_workers(invalid).is_err());
                assert_eq!(session.sweep_workers(), workers);
            }
            for request in [AnalysisRequest::Infer, explicit_sweep()] {
                let RunOutput::ParameterSweep { result, .. } = session.run(request).unwrap() else {
                    panic!("expected a parameter sweep");
                };
                assert_eq!(result.step_values, [1_000., 2_000.]);
                let out = session.circuit().get_node_index("out").unwrap() - 1;
                assert!((result.node_voltages[0][out] - 5.).abs() < 1e-8);
                assert!((result.node_voltages[1][out] - 10. / 3.).abs() < 1e-8);
            }
            check_operating_point(&mut session, AnalysisRequest::OperatingPoint);
        }
        // Reconfiguring workers must not restore a stale prepared netlist.
        session.circuit_mut();
        session.set_sweep_workers(1).unwrap();
        assert!(session.run(explicit_sweep()).is_err());
    }

    #[test]
    fn sweeps_refuse_authored_models_and_subcircuits_omitted_from_the_document() {
        for declaration in [".MODEL", ".MODEL;", ".SUBCKT", ".SUBCKT UNUSED a b"] {
            let text = format!("{DIVIDER}{PARAMETER_STEP}{declaration}\n");
            let prepared = parse_prepared_netlist(&text).unwrap().without_source_text();
            assert!(prepared.document().models.is_empty());
            assert!(prepared.document().subcircuits.is_empty());
            let mut session = SimulationSession::from_prepared(prepared).unwrap();

            for request in [AnalysisRequest::Infer, explicit_sweep()] {
                let error = session.run(request).unwrap_err();
                let directive = if declaration.starts_with(".MODEL") {
                    ".MODEL"
                } else {
                    ".SUBCKT"
                };
                assert!(
                    matches!(error, SpicError::Analysis(message) if message.contains(directive))
                );
            }
            check_operating_point(&mut session, AnalysisRequest::OperatingPoint);
        }
    }

    #[test]
    fn authored_parameter_step_refuses_even_an_unparsed_non_operating_point_analysis() {
        let malformed = format!("{DIVIDER}{PARAMETER_STEP}.AC LIN 3\n");
        let prepared = parse_prepared_netlist(&malformed)
            .unwrap()
            .without_source_text();
        let mut session = SimulationSession::from_prepared(prepared).unwrap();
        assert!(matches!(session.analyses(), [spec] if is_authored_parameter_step(spec)));
        let error = session.run(AnalysisRequest::Infer).unwrap_err();
        assert!(
            matches!(error, SpicError::Analysis(message) if message.contains("DC operating-point") && message.contains(".AC"))
        );
        let error = session.run(explicit_sweep()).unwrap_err();
        assert!(
            matches!(error, SpicError::Analysis(message) if message.contains("malformed") && message.contains(".AC"))
        );
        check_operating_point(&mut session, AnalysisRequest::OperatingPoint);

        let valid = format!("{DIVIDER}{PARAMETER_STEP}.AC LIN 3 1 5\n");
        let mut session = SimulationSession::from_netlist(&valid).unwrap();
        assert!(matches!(
            session.run(explicit_sweep()).unwrap(),
            RunOutput::ParameterSweep { .. }
        ));
        check_operating_point(&mut session, AnalysisRequest::OperatingPoint);
    }

    #[test]
    fn materialized_sessions_require_bindings_only_for_parameter_steps() {
        let text = format!("{DIVIDER}{PARAMETER_STEP}.OP\n");
        let document = parse_netlist_document(&text).unwrap();
        let mut sessions = [
            SimulationSession::from_document(&document).unwrap(),
            SimulationSession::from_parsed(parse_netlist_full(&text).unwrap()).unwrap(),
            SimulationSession::new(
                parse_netlist_full(DIVIDER).unwrap().circuit,
                vec![AnalysisSpec::Step(".step param ; missing operands".into())],
            ),
        ];
        for session in &mut sessions {
            let error = session.run(AnalysisRequest::Infer).unwrap_err();
            assert!(
                matches!(error, SpicError::Analysis(message) if message.contains("requires a prepared netlist"))
            );
            check_operating_point(session, AnalysisRequest::OperatingPoint);
        }

        let temperatures = format!("{DIVIDER}.STEP TEMP 0 20 10 ; PARAM mentioned in a comment\n");
        let mut session =
            SimulationSession::from_parsed(parse_netlist_full(&temperatures).unwrap()).unwrap();
        let RunOutput::ParameterSweep { result, .. } = session.run(AnalysisRequest::Infer).unwrap()
        else {
            panic!("expected a temperature sweep");
        };
        assert_eq!(result.step_values, [0., 10., 20.]);
        check_operating_point(&mut session, AnalysisRequest::OperatingPoint);
    }
}
