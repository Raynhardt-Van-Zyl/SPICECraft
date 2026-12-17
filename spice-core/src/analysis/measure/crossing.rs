use super::{interpolate_segment, validate_trace, Edge, Samples, VoltageProbe};
use crate::{circuit::Circuit, Result, SpicError};

/// A transient voltage threshold. Count matching arrivals after TD.
/// Remaining at the threshold for several samples counts as one arrival.
#[derive(Debug, Clone)]
pub struct Crossing {
    pub probe: String,
    pub threshold: f64,
    pub edge: Edge,
    /// One-based crossing number, or None for LAST.
    pub count: Option<usize>,
    /// Ignore crossings at or before this absolute time in seconds.
    pub delay: Option<f64>,
}

impl Crossing {
    pub(super) fn evaluate(
        &self,
        circuit: Option<&Circuit>,
        samples: &Samples<'_>,
        find: Option<&str>,
    ) -> Result<f64> {
        let Samples::Transient(result) = samples else {
            return Err(SpicError::Analysis(
                "WHEN requires transient samples".into(),
            ));
        };
        if !self.threshold.is_finite()
            || self.delay.is_some_and(|td| !td.is_finite() || td < 0.0)
            || self.count == Some(0)
        {
            return Err(SpicError::Analysis(
                "invalid WHEN threshold, delay or crossing count".into(),
            ));
        }
        let times = &result.time_points;
        let trigger = VoltageProbe::parse(circuit, &self.probe)?;
        let levels = trigger.trace(result)?;
        validate_trace(Some(times), &levels)?;
        let signal = if let Some(expr) = find {
            let probe = VoltageProbe::parse(circuit, expr)?;
            if circuit.is_none() && !same_signal(&trigger, &probe) {
                return Err(SpicError::Analysis(
                    "FIND WHEN with two signals requires a circuit".into(),
                ));
            }
            let values = probe.trace(result)?;
            validate_trace(None, &values)?;
            Some(values)
        } else {
            None
        };

        let mut matches = 0;
        let mut last = None;
        for (i, pair) in levels.windows(2).enumerate() {
            // A strict departure side and inclusive arrival side assign an
            // exact sample hit to one segment, even on a flat threshold.
            let (low, high) = if pair[0] < self.threshold
                && pair[1] >= self.threshold
                && !matches!(self.edge, Edge::Falling)
            {
                (i, i + 1)
            } else if pair[0] > self.threshold
                && pair[1] <= self.threshold
                && !matches!(self.edge, Edge::Rising)
            {
                (i + 1, i)
            } else {
                continue;
            };
            let at_crossing =
                |values: &[f64]| interpolate_segment(&levels, values, low, high, self.threshold);
            let time = at_crossing(times);
            if self.delay.is_some_and(|td| time <= td) {
                continue;
            }
            matches += 1;
            // Interpolate with the original voltage fraction. The crossing
            // time can round to one endpoint on a very short interval.
            let value = signal.as_deref().map_or(time, at_crossing);
            if self.count == Some(matches) {
                return Ok(value);
            }
            last = Some(value);
        }
        if let (None, Some(value)) = (self.count, last) {
            return Ok(value);
        }
        let selector = match self.edge {
            Edge::Rising => "RISE",
            Edge::Falling => "FALL",
            Edge::Either => "CROSS",
        };
        let count = self.count.map_or_else(|| "LAST".into(), |n| n.to_string());
        let delay = self
            .delay
            .map_or_else(String::new, |td| format!(" TD={td}"));
        Err(SpicError::Analysis(format!(
            "WHEN {}={} {selector}={count}{delay} not found in the recorded interval",
            self.probe, self.threshold
        )))
    }
}

fn same_signal(a: &VoltageProbe<'_>, b: &VoltageProbe<'_>) -> bool {
    // With no circuit, the wrapper has just one anonymous trace plus ground.
    let a = if a.positive.index == 0 {
        &a.negative
    } else {
        &a.positive
    };
    let b = if b.positive.index == 0 {
        &b.negative
    } else {
        &b.positive
    };
    a.index == 0 || b.index == 0 || a.name.eq_ignore_ascii_case(b.name)
}
