//! DC temperature steps can use the live circuit or independent copies
//! assembled from an unchanged prepared netlist.
use super::{AnalysisSpec, ParamSweepAnalysis, RunOutput, SimulationSession};
use crate::{
    analysis::param_sweep::TemperatureGrid, circuit::validate_temperature, decimal::literal_value,
    netlist::ParameterStep, Result, SpicError,
};

impl SimulationSession {
    pub(super) fn infer_temperature_sweep(&mut self) -> Result<Option<RunOutput>> {
        let mut steps = self.analyses.iter().filter_map(|spec| match spec {
            AnalysisSpec::Step(line) => Some(line.split(';').next().unwrap_or_default()),
            _ => None,
        });
        let Some(line) = steps.next() else {
            return Ok(None);
        };
        if steps.next().is_some() {
            return Err(SpicError::Analysis(
                "only one .STEP directive is supported".into(),
            ));
        }
        let mut words = line.split_whitespace();
        if !words
            .next()
            .is_some_and(|word| word.eq_ignore_ascii_case(".STEP"))
            || !words
                .next()
                .is_some_and(|word| word.eq_ignore_ascii_case("TEMP"))
        {
            return Err(SpicError::Analysis(format!(
                "unsupported .STEP directive: {line}"
            )));
        }
        if self
            .analyses
            .iter()
            .any(|spec| !matches!(spec, AnalysisSpec::OperatingPoint | AnalysisSpec::Step(_)))
        {
            return Err(SpicError::Analysis(
                ".STEP TEMP supports DC operating-point analysis only".into(),
            ));
        }

        let (start, stop, values) =
            temperature_grid(words).map_err(|error| self.locate_step(error))?;
        let (circuit, parallel) = self.private_trial_inputs();
        let result = ParamSweepAnalysis::new().sweep_temperature_grid(
            circuit,
            TemperatureGrid::Values(&values),
            parallel,
        )?;
        Ok(Some(RunOutput::ParameterSweep {
            nodes: self.node_names(),
            start,
            stop,
            result,
        }))
    }
}

fn check_temperature(celsius: f64, word: &str) -> Result<()> {
    validate_temperature(celsius).map_err(|_| {
        SpicError::Analysis(format!(
            ".STEP TEMP '{word}' must be finite and above absolute zero"
        ))
    })
}

fn temperature_grid(mut words: std::str::SplitWhitespace<'_>) -> Result<(f64, f64, Vec<f64>)> {
    let invalid = || {
        SpicError::Analysis(
            ".STEP TEMP requires start, stop and increment or LIST followed by temperatures in °C"
                .into(),
        )
    };
    let first = words.next().ok_or_else(invalid)?;
    if first.eq_ignore_ascii_case("LIST") {
        let mut values = Vec::new();
        for word in words {
            if values.len() == 1_000_000 {
                return Err(SpicError::Analysis(
                    ".STEP TEMP exceeds 1000000 samples".into(),
                ));
            }
            let value = literal_value(word).ok_or_else(|| {
                SpicError::Analysis(format!("invalid .STEP TEMP literal '{word}'"))
            })?;
            check_temperature(value, word)?;
            values.push(value);
        }
        let start = *values.first().ok_or_else(invalid)?;
        let stop = *values.last().ok_or_else(invalid)?;
        return Ok((start, stop, values));
    }
    let (Some(stop), Some(increment), None) = (words.next(), words.next(), words.next()) else {
        return Err(invalid());
    };
    let step = ParameterStep::from_literals("TEMP", first, stop, increment)?;
    // Check the requested bounds even if the last sample falls short of the stop.
    check_temperature(step.start(), first)?;
    check_temperature(step.stop(), stop)?;
    Ok((step.start(), step.stop(), step.sample_values()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        analysis::param_sweep::take_temperature_assemblies,
        engine::{AnalysisRequest, ParameterSweepKind},
        parser::parse_prepared_netlist,
        solver::sparse_solver::take_factorization_counts,
    };
    use std::fmt::Write;

    fn session(step: &str) -> SimulationSession {
        // 99 node voltages and one branch current force sparse DC. A
        // linear circuit needs exactly one numeric factorization per point.
        let mut deck = format!("V1 in 0 2\nRa in out 1k TC=0.01\nRb out 0 1k\n{step}\n");
        for i in 0..97 {
            writeln!(deck, "R{i} n{i} 0 1k").unwrap();
        }
        let prepared = parse_prepared_netlist(&deck).unwrap().without_source_text();
        let mut session = SimulationSession::from_prepared(prepared).unwrap();
        session.set_sweep_workers(4).unwrap();
        take_factorization_counts();
        take_temperature_assemblies();
        session
    }

    #[test]
    fn prepared_temperature_jobs_reuse_private_circuits_until_mutable_access() {
        let mut session = session(".STEP TEMP 20 83 1");
        let fixed = AnalysisRequest::ParameterSweep {
            sweep: ParameterSweepKind::Temperature,
            start: 20.,
            stop: 83.,
            points: 64,
        };
        for request in [AnalysisRequest::Infer, fixed.clone()] {
            let RunOutput::ParameterSweep { result, .. } = session.run(request).unwrap() else {
                panic!("expected a temperature sweep");
            };
            assert_eq!(result.node_voltages.len(), 64);
            assert_eq!(take_factorization_counts(), (0, 0));
            assert_eq!(session.sweep_executor.take_factorization_counts(), (64, 64));
            // With 64 points, each job has at least 8 trials on this pool.
            assert!((1..=8).contains(&take_temperature_assemblies()));
        }

        session.circuit_mut();
        session.run(fixed).unwrap();
        assert_eq!(take_factorization_counts(), (64, 64));
        assert_eq!(session.sweep_executor.take_factorization_counts(), (0, 0));
        assert_eq!(take_temperature_assemblies(), 0);
    }

    #[test]
    fn invalid_lists_and_single_points_never_dispatch_a_private_trial() {
        for (step, expected) in [(".STEP TEMP LIST 20 30 -300", 0), (".STEP TEMP LIST 20", 1)] {
            let mut session = session(step);
            let result = session.run(AnalysisRequest::Infer);
            assert_eq!(result.is_ok(), expected == 1);
            assert_eq!(take_factorization_counts(), (expected, expected));
            assert_eq!(session.sweep_executor.take_factorization_counts(), (0, 0));
            assert_eq!(take_temperature_assemblies(), 0);
        }
    }
}
