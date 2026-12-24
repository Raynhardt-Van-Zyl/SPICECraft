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
                let find = |is: fn(&AnalysisSpec) -> bool| self.analyses.iter().position(is);
                let (message, card) = match find(|a| matches!(a, Fourier(_))) {
                    Some(card) => (".FOUR requires exactly one .TRAN analysis", Some(card)),
                    None => (
                        ".MEAS requires one .TRAN, .AC or single-target .DC analysis",
                        find(|a| matches!(a, Measure(_))),
                    ),
                };
                let error = SpicError::Analysis(message.into());
                return Err(self.locate_analysis(card.unwrap_or_default(), error));
            }
        };
        let request = AnalysisRequest::infer_from_specs(std::slice::from_ref(plot));
        let mut measurements = MeasureEvaluator::new();
        let mut fourier = None;
        // Position of the card of each measurement.
        let mut cards = Vec::new();
        for (card, spec) in self.analyses.iter().enumerate() {
            match spec {
                Measure(line) => {
                    let measurement = Measurement::from_directive(line)
                        .map_err(|error| self.locate_analysis(card, error))?;
                    if measurement.analysis_type != kind {
                        let error = SpicError::Analysis(format!(
                            ".MEAS '{}' does not match the selected analysis",
                            measurement.name
                        ));
                        return Err(self.locate_analysis(card, error));
                    }
                    measurements.add_measurement(measurement);
                    cards.push(card);
                }
                Fourier(line) => {
                    if kind != AnalysisKind::Tran || fourier.is_some() {
                        let message = "one .FOUR requires one .TRAN analysis";
                        return Err(self.locate_analysis(card, SpicError::Analysis(message.into())));
                    }
                    let request = parse_fourier_directive(line).ok_or_else(|| {
                        let message = "expected .FOUR <frequency> V(node) or V(positive,negative)";
                        self.locate_analysis(card, SpicError::Parse(message.into()))
                    })?;
                    fourier = Some((card, request));
                }
                _ => {}
            }
        }
        measurements
            .validate_names(kind)
            .map_err(|(index, error)| self.locate_analysis(cards[index], error))?;
        if let (Some((card, _)), Some(&measured)) = (&fourier, cards.first()) {
            let message = "cannot combine .MEAS and .FOUR in one report";
            let error = SpicError::Analysis(message.into());
            return Err(self.locate_analysis(measured.max(*card), error));
        }

        let mut currents = BranchTraces::requested(&measurements.measurements);
        let output = match self.run_recording(request, &mut currents) {
            Ok(output) => output,
            // The run was right until a measurement read a current.
            Err(error) => {
                let mut requests = measurements.measurements.iter();
                let index = currents.failed().and_then(|name| {
                    requests.position(|m| BranchTraces::requested([m]).contains(name))
                });
                return Err(match index {
                    Some(index) => self.locate_analysis(cards[index], error),
                    None => error,
                });
            }
        };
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
                if let Some((card, (node, frequency, count))) = fourier {
                    let sample_count = result.time_points.len();
                    let result =
                        super::transient_node_trace(&self.circuit, &result.voltages, &node)
                            .and_then(|signal| {
                                FourierAnalysis::new(frequency)
                                    .num_harmonics(count)
                                    .signal_name(&node)
                                    .try_run_with_signal(&result.time_points, &signal)
                            })
                            .map_err(|error| self.locate_analysis(card, error))?;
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
        .map_err(|(index, error)| self.locate_analysis(cards[index], error))?;
        Ok(Some(RunOutput::Measurements {
            analysis: kind,
            results,
        }))
    }
}
