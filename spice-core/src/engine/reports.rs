//! Resolve a netlist report against a single matching simulation. Results are
//! only published after every requested measurement has succeeded.
use super::{AnalysisRequest, AnalysisSpec, RunOutput, SimulationSession};
use crate::{
    analysis::{
        measure::AnalysisKind, parse_fourier_directive, FourierAnalysis, MeasureEvaluator,
        Measurement,
    },
    Result, SpicError,
};
use std::collections::HashSet;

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
        let mut names = HashSet::new();
        let mut fourier = None;
        for spec in &self.analyses {
            match spec {
                Measure(line) => {
                    let measurement = Measurement::from_directive(line)?;
                    if measurement.analysis_type != kind {
                        return Err(SpicError::Analysis(format!(
                            ".MEAS '{}' does not match the selected analysis",
                            measurement.name
                        )));
                    }
                    if !names.insert(measurement.name.to_ascii_uppercase()) {
                        return Err(SpicError::Analysis(format!(
                            "duplicate .MEAS name '{}'",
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
                    fourier = Some(parse_fourier_directive(line).ok_or_else(|| {
                        SpicError::Parse(
                            "expected .FOUR <frequency> V(node) or V(positive,negative)".into(),
                        )
                    })?);
                }
                _ => {}
            }
        }
        if fourier.is_some() && !measurements.measurements.is_empty() {
            return Err(SpicError::Analysis(
                "cannot combine .MEAS and .FOUR in one report".into(),
            ));
        }

        let results = match self.run(request)? {
            RunOutput::DcSweep { result, .. } => {
                measurements.evaluate_dc_with_circuit(&self.circuit, &result)?
            }
            RunOutput::Ac { results, .. } => {
                measurements.evaluate_ac_with_circuit(&self.circuit, &results)?
            }
            RunOutput::Transient {
                result,
                time_step,
                stop_time,
                ..
            } => {
                if let Some((node, frequency, count)) = fourier {
                    let signal =
                        super::transient_node_trace(&self.circuit, &result.voltages, &node)?;
                    let sample_count = result.time_points.len();
                    let result = FourierAnalysis::new(frequency)
                        .num_harmonics(count)
                        .signal_name(&node)
                        .try_run_with_signal(&result.time_points, &signal)?;
                    return Ok(Some(RunOutput::Fourier {
                        node,
                        time_step,
                        stop_time,
                        sample_count,
                        result,
                    }));
                }
                measurements.evaluate_transient_with_circuit(&self.circuit, &result)?
            }
            _ => unreachable!("the report request was validated as a DC, AC or transient plot"),
        };
        Ok(Some(RunOutput::Measurements {
            analysis: kind,
            results,
        }))
    }
}
