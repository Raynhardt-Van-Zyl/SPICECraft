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
        if steps.next().is_some() {
            return Err(SpicError::Analysis(
                "only one .STEP directive is supported".into(),
            ));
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

        let (start, stop, values) = temperature_grid(words)?;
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
    validate_temperature(step.start())?;
    validate_temperature(step.stop())?;
    Ok((step.start(), step.stop(), step.sample_values()?))
}
