//! Resolve a netlist report against a single matching simulation. Results are
//! only published after every requested measurement has succeeded.
use super::{AnalysisRequest, AnalysisSpec, RunOutput, SimulationSession};
use crate::{
    analysis::{
        measure::{AnalysisKind, BranchTraces, Samples},
        parse_fourier_directive, FourierAnalysis, MeasureEvaluator, Measurement,
    },
    Result, SpicError,
};

impl SimulationSession {
    pub(super) fn infer_report(&mut self) -> Result<Option<RunOutput>> {
        use AnalysisSpec::{
            AcSweep, DcSweep, Fourier, Measure, Transient, TransientUic, TransientWindow,
        };

        if !self
            .analyses
            .iter()
            .any(|a| matches!(a, Measure(_) | Fourier(_)))
        {
            return Ok(None);
        }
        let mut plots = self
            .analyses
            .iter()
            .filter(|a| !matches!(a, Measure(_) | Fourier(_)));
        let (kind, plot) = match (plots.next(), plots.next()) {
            (
                Some(plot @ (Transient { .. } | TransientWindow { .. } | TransientUic { .. })),
                None,
            ) => (AnalysisKind::Tran, plot),
            (Some(plot @ DcSweep { .. }), None) => (AnalysisKind::Dc, plot),
            (Some(plot @ AcSweep { .. }), None) => (AnalysisKind::Ac, plot),
            _ => {
                let message = if self.analyses.iter().any(|a| matches!(a, Fourier(_))) {
                    ".FOUR requires exactly one .TRAN analysis"
                } else {
                    ".MEAS requires one .TRAN, .AC or single-target .DC analysis"
                };
                return Err(SpicError::Analysis(message.into()));
            }
        };
        let request = AnalysisRequest::infer_from_specs(std::slice::from_ref(plot));
        let mut measurements = MeasureEvaluator::new();
        let mut fourier = None;
        for spec in &self.analyses {
            match spec {
                Measure(line) => {
                    let measurement = Measurement::from_directive(line)
                        .map_err(|error| self.locate_directive(line, error))?;
                    if measurement.analysis_type != kind {
                        return Err(SpicError::Analysis(format!(
                            ".MEAS '{}' does not match the selected analysis",
                            measurement.name
                        )));
                    }
                    measurements.add_measurement(measurement);
                }
                Fourier(line) => {
                    if kind != AnalysisKind::Tran || fourier.is_some() {
                        return Err(SpicError::Analysis(
                            "one .FOUR requires one .TRAN analysis".into(),
                        ));
                    }
                    let request = parse_fourier_directive(line).ok_or_else(|| {
                        SpicError::Parse(
                            "expected .FOUR <frequency> V(node) or V(positive,negative)".into(),
                        )
                    })?;
                    fourier = Some((line.clone(), request));
                }
                _ => {}
            }
        }
        measurements
            .validate_names(kind)
            .map_err(|failed| self.locate_measurement(failed))?;
        if fourier.is_some() && !measurements.measurements.is_empty() {
            return Err(SpicError::Analysis(
                "cannot combine .MEAS and .FOUR in one report".into(),
            ));
        }

        let mut currents = BranchTraces::requested(&measurements.measurements);
        let output = self.run_recording(request, &mut currents)?;
        let circuit = Some(&self.circuit);
        let results = match output {
            RunOutput::DcSweep { result, .. } => {
                measurements.evaluate(circuit, Samples::Dc(&result, &currents))
            }
            RunOutput::Ac { results, .. } => measurements.evaluate(circuit, Samples::ac(&results)),
            RunOutput::Transient {
                result,
                time_step,
                stop_time,
                ..
            } => {
                if let Some((line, (node, frequency, count))) = fourier {
                    let sample_count = result.time_points.len();
                    let result =
                        super::transient_node_trace(&self.circuit, &result.voltages, &node)
                            .and_then(|signal| {
                                FourierAnalysis::new(frequency)
                                    .num_harmonics(count)
                                    .signal_name(&node)
                                    .try_run_with_signal(&result.time_points, &signal)
                            })
                            .map_err(|error| self.locate_directive(&line, error))?;
                    return Ok(Some(RunOutput::Fourier {
                        node,
                        time_step,
                        stop_time,
                        sample_count,
                        result,
                    }));
                }
                measurements.evaluate(circuit, Samples::Transient(&result, &currents))
            }
            _ => unreachable!("the report request was validated as a DC, AC or transient plot"),
        }
        .map_err(|failed| self.locate_measurement(failed))?;
        Ok(Some(RunOutput::Measurements {
            analysis: kind,
            results,
        }))
    }

    /// Point at the card of a measurement that failed.
    fn locate_measurement(&self, (index, error): (usize, SpicError)) -> SpicError {
        let mut lines = self.analyses.iter().filter_map(|spec| match spec {
            AnalysisSpec::Measure(line) => Some(line),
            _ => None,
        });
        match lines.nth(index) {
            Some(line) => self.locate_directive(line, error),
            None => error,
        }
    }
}
