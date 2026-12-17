use super::{interpolate_segment, samples::Probe, validate_axis, validate_trace, Edge, Samples};
use crate::{circuit::Circuit, Result, SpicError};

/// An independent time reference for a TRIG or TARG event.
#[derive(Debug, Clone)]
pub enum TimingEvent {
    /// Absolute time in seconds, independent of the recorded interval.
    At(f64),
    Crossing(Crossing),
}

impl TimingEvent {
    pub(super) fn delay_to(
        &self,
        target: &Self,
        circuit: Option<&Circuit>,
        samples: &Samples<'_>,
    ) -> Result<f64> {
        if !matches!(samples, Samples::Transient(..)) {
            return Err(SpicError::Analysis(
                "TRIG and TARG require transient samples".into(),
            ));
        }
        if let (None, Self::Crossing(a), Self::Crossing(b)) = (circuit, self, target) {
            if !compatible_signals(
                &samples.probe(None, &a.probe)?,
                &samples.probe(None, &b.probe)?,
            ) {
                return Err(SpicError::Analysis(
                    "TRIG and TARG with two signals require a circuit".into(),
                ));
            }
        }
        let time = |event: &Self, name: &str| match event {
            Self::At(at) => Ok(*at),
            Self::Crossing(condition) => {
                condition
                    .evaluate(circuit, samples, None)
                    .map_err(|error| match error {
                        SpicError::Analysis(message) => {
                            SpicError::Analysis(format!("{name} {message}"))
                        }
                        other => other,
                    })
            }
        };
        // Each selector counts from its own TD, including targets occurring
        // before the selected trigger. Both events use the same saved trace.
        let start = time(self, "TRIG")?;
        let delay = time(target, "TARG")? - start;
        if !delay.is_finite() {
            return Err(SpicError::Analysis("non-finite TRIG to TARG delay".into()));
        }
        Ok(delay)
    }
}

/// A threshold on a scalar trace. Only transient crossings support TD.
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
        if self.delay.is_some() && !matches!(samples, Samples::Transient(..)) {
            return Err(SpicError::Analysis("TD requires transient samples".into()));
        }
        if !self.threshold.is_finite()
            || self.delay.is_some_and(|td| !td.is_finite() || td < 0.0)
            || self.count == Some(0)
        {
            return Err(SpicError::Analysis(
                "invalid WHEN threshold, delay or crossing count".into(),
            ));
        }
        let axis = samples.axis();
        let trigger = samples.probe(circuit, &self.probe)?;
        let levels = samples.trace(&trigger)?;
        validate_trace(None, &levels)?;
        validate_axis(axis, levels.len(), samples.descending())?;
        let signal = if let Some(expr) = find {
            let probe = samples.probe(circuit, expr)?;
            if circuit.is_none() && !compatible_signals(&trigger, &probe) {
                return Err(SpicError::Analysis(
                    "FIND WHEN with two signals requires a circuit".into(),
                ));
            }
            let values = samples.trace(&probe)?;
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
            let coordinate = at_crossing(axis);
            if self.delay.is_some_and(|td| coordinate <= td) {
                continue;
            }
            matches += 1;
            // Interpolate with the original crossing fraction. The crossing
            // coordinate can round to one endpoint on a very short interval.
            let value = signal.as_deref().map_or(coordinate, at_crossing);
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

fn compatible_signals(a: &Probe<'_>, b: &Probe<'_>) -> bool {
    // Without a circuit, only the voltage trace is anonymous. Branch
    // currents are recorded by name and can be combined with any signal.
    let (Probe::Voltage(a), Probe::Voltage(b)) = (a, b) else {
        return true;
    };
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
