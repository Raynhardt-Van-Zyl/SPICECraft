mod crossing;
mod directive;
mod window;

pub use crossing::{Crossing, TimingEvent};
pub(crate) use directive::voltage_probe;
pub use window::WindowStatistic;

use crate::analysis::{ACResult, TransientResult};
use crate::circuit::Circuit;
use crate::{Result, SpicError};
use nalgebra::DVector;
use std::collections::HashMap;

#[derive(Debug, Clone)]
pub enum MeasureType {
    Rms,
    Avg,
    Pp,
    Max,
    Min,
    Peak,
    Sum,
    Integr,
    /// A transient statistic on a nonempty interval, in absolute seconds.
    /// Omitted endpoints default to the first or last recorded sample.
    Window {
        statistic: WindowStatistic,
        from: Option<f64>,
        to: Option<f64>,
    },
    FindWhen {
        expr: String,
        condition: String,
        edge: Edge,
    },
    /// Signed delay in seconds, measured as target time minus trigger time.
    Delay {
        trigger: TimingEvent,
        target: TimingEvent,
    },
    /// The crossing time itself, or a second voltage sampled at that crossing.
    When {
        condition: Crossing,
        find: Option<String>,
    },
    FindAt {
        expr: String,
        at: f64,
    },
    Rise {
        count: usize,
        threshold: f64,
    },
    Fall {
        count: usize,
        threshold: f64,
    },
}

#[derive(Debug, Clone, Copy)]
pub enum Edge {
    Rising,
    Falling,
    Either,
}

#[derive(Debug, Clone)]
pub struct Measurement {
    pub name: String,
    pub measure_type: MeasureType,
    pub expr: String,
    pub analysis_type: AnalysisKind,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AnalysisKind {
    Dc,
    Ac,
    Tran,
}

#[derive(Debug, Clone)]
pub struct MeasureResult {
    pub name: String,
    pub value: f64,
    pub measure_type: MeasureType,
}

impl Measurement {
    pub fn new_rms(name: &str, expr: &str) -> Self {
        Self {
            name: name.to_string(),
            measure_type: MeasureType::Rms,
            expr: expr.to_string(),
            analysis_type: AnalysisKind::Tran,
        }
    }

    pub fn new_avg(name: &str, expr: &str) -> Self {
        Self {
            name: name.to_string(),
            measure_type: MeasureType::Avg,
            expr: expr.to_string(),
            analysis_type: AnalysisKind::Tran,
        }
    }

    pub fn new_pp(name: &str, expr: &str) -> Self {
        Self {
            name: name.to_string(),
            measure_type: MeasureType::Pp,
            expr: expr.to_string(),
            analysis_type: AnalysisKind::Tran,
        }
    }

    pub fn new_max(name: &str, expr: &str) -> Self {
        Self {
            name: name.to_string(),
            measure_type: MeasureType::Max,
            expr: expr.to_string(),
            analysis_type: AnalysisKind::Tran,
        }
    }

    pub fn new_min(name: &str, expr: &str) -> Self {
        Self {
            name: name.to_string(),
            measure_type: MeasureType::Min,
            expr: expr.to_string(),
            analysis_type: AnalysisKind::Tran,
        }
    }

    /// Maximum voltage magnitude over the recorded AC frequencies.
    pub fn new_ac_max(name: &str, expr: &str) -> Self {
        Self {
            analysis_type: AnalysisKind::Ac,
            ..Self::new_max(name, expr)
        }
    }

    /// Minimum voltage magnitude over the recorded AC frequencies.
    pub fn new_ac_min(name: &str, expr: &str) -> Self {
        Self {
            analysis_type: AnalysisKind::Ac,
            ..Self::new_min(name, expr)
        }
    }

    pub fn new_find_when(name: &str, expr: &str, condition: &str, edge: Edge) -> Self {
        Self {
            name: name.to_string(),
            measure_type: MeasureType::FindWhen {
                expr: expr.to_string(),
                condition: condition.to_string(),
                edge,
            },
            expr: condition.to_string(),
            analysis_type: AnalysisKind::Tran,
        }
    }
}

fn validate_trace(times: Option<&[f64]>, values: &[f64]) -> Result<()> {
    if values.is_empty() || !values.iter().all(|v| v.is_finite()) {
        return Err(SpicError::Analysis(
            "measurement trace requires nonempty, finite samples".into(),
        ));
    }
    if let Some(t) = times {
        if t.len() != values.len()
            || !t.iter().all(|x| x.is_finite())
            || t.windows(2).any(|w| w[0] >= w[1])
        {
            return Err(SpicError::Analysis(
                "measurement requires one strictly increasing, finite timestamp per sample".into(),
            ));
        }
    }
    Ok(())
}

// Evaluate a single trace. With timestamps, the samples define a piecewise
// linear function. Without them each sample has equal statistical weight.
pub(crate) fn measure_trace(
    kind: &MeasureType,
    times: Option<&[f64]>,
    values: &[f64],
) -> Result<f64> {
    validate_trace(times, values)?;
    if let Some(t) = times {
        if t.len() < 2 && matches!(kind, MeasureType::Avg | MeasureType::Rms) {
            return Err(SpicError::Analysis(
                "transient average and RMS require a nonzero time interval".into(),
            ));
        }
        match kind {
            MeasureType::Integr => return integral(t, values),
            MeasureType::FindAt { at, .. } => return interpolate(t, values, *at),
            _ => {}
        }
    } else if matches!(kind, MeasureType::Integr | MeasureType::FindAt { .. }) {
        return Err(SpicError::Analysis(
            "INTEG and FIND AT require transient timestamps".into(),
        ));
    }

    let min = values.iter().copied().fold(f64::INFINITY, f64::min);
    let max = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    match kind {
        MeasureType::Min => return Ok(min),
        MeasureType::Max => return Ok(max),
        MeasureType::Pp if (max - min).is_finite() => return Ok(max - min),
        MeasureType::Pp => return Err(SpicError::Analysis("peak-to-peak value overflowed".into())),
        MeasureType::Avg | MeasureType::Rms => {}
        _ => return Err(SpicError::Analysis("unsupported measurement type".into())),
    }

    let rms = matches!(kind, MeasureType::Rms);
    if min == max {
        return Ok(if rms { max.abs() } else { max });
    }
    // Leave headroom at f64::MAX and normalize tiny signals before weighting.
    let peak = min.abs().max(max.abs());
    let scale = if peak > f64::MAX / 2.0 {
        2.0
    } else {
        peak.min(1.0)
    };
    // Bound last-bit rounding errors before restoring the voltage scale.
    Ok(if rms {
        root_mean_square(times, values, scale).min(peak / scale) * scale
    } else {
        average(times, values, scale).clamp(min / scale, max / scale) * scale
    })
}

fn integral(times: &[f64], values: &[f64]) -> Result<f64> {
    let last = times.len() - 1;
    if last == 0 {
        return Err(SpicError::Analysis(
            "transient INTEG requires a nonzero time interval".into(),
        ));
    }

    // In the trapezoidal rule each sample has half the duration of its
    // adjacent intervals. Keep the contributions separate so a small sample
    // between large opposite voltages survives the compensated sum.
    let mut sum = 0.0;
    let mut correction = 0.0;
    for (i, &v) in values.iter().enumerate() {
        let start = times[i.saturating_sub(1)];
        let end = times[(i + 1).min(last)];
        // Delay halving until after summation, including for subnormal
        // durations and voltages. A span may exceed f64::MAX.
        let duration = end - start;
        let term = if duration.is_finite() {
            v * duration
        } else {
            (v * end.midpoint(-start)) * 2.0
        };
        add_compensated(&mut sum, &mut correction, term);
    }
    let area = (sum + correction) * 0.5;
    if area.is_finite() {
        return Ok(area);
    }

    // Individual areas can overflow even when the signed result is finite.
    // Retry with duration-normalized weights and headroom for the sum.
    let half_mean = average(Some(times), values, 2.0);
    let area = half_mean * times[last].midpoint(-times[0]) * 4.0;
    if area.is_finite() {
        Ok(area)
    } else {
        Err(SpicError::Analysis("transient INTEG overflowed".into()))
    }
}

fn interpolate(times: &[f64], values: &[f64], at: f64) -> Result<f64> {
    let start = times[0];
    let end = times[times.len() - 1];
    if !at.is_finite() || !(start..=end).contains(&at) {
        return Err(SpicError::Analysis(format!(
            "FIND AT={at} must be finite and within the recorded interval [{start}, {end}] s"
        )));
    }
    let right = times.partition_point(|&t| t < at);
    if times[right] == at {
        return Ok(values[right]);
    }

    Ok(interpolate_segment(times, values, right - 1, right, at))
}

// The independent coordinate may be time (FIND AT) or voltage (WHEN).
// Interpolate from the nearer endpoint to retain tiny fractions.
fn interpolate_segment(axis: &[f64], values: &[f64], low: usize, high: usize, at: f64) -> f64 {
    let (a, b) = (axis[low], axis[high]);
    if at == a {
        return values[low];
    }
    if at == b {
        return values[high];
    }
    let (near, far, distance) = if at - a <= b - at {
        (values[low], values[high], at - a)
    } else {
        (values[high], values[low], b - at)
    };
    let span = b - a;
    let fraction = if span.is_finite() {
        distance / span
    } else {
        (distance * 0.5) / b.midpoint(-a)
    };
    let delta = far - near;
    if !delta.is_finite() {
        // Opposite signs make a convex sum safe even when the difference overflows.
        near * (1.0 - fraction) + far * fraction
    } else if !fraction.is_normal() {
        let root = distance.sqrt() / root_duration(a, b);
        near + delta * root * root
    } else {
        delta.mul_add(fraction, near)
    }
}

fn root_mean_square(times: Option<&[f64]>, values: &[f64], scale: f64) -> f64 {
    let Some(t) = times else {
        let root_count = (values.len() as f64).sqrt();
        return values
            .iter()
            .fold(0.0, |rms, &v| rms.hypot(v / scale / root_count));
    };
    let root_total = root_duration(t[0], t[t.len() - 1]);
    let mut rms = 0.0_f64;
    for (interval, pair) in t.windows(2).zip(values.windows(2)) {
        let a = pair[0] / scale;
        let b = pair[1] / scale;
        // For a linear ramp, mean(v²) = mid² + (half delta)² / 3.
        // hypot avoids squaring large or tiny voltages directly.
        let w = root_duration(interval[0], interval[1]) / root_total;
        rms = rms
            .hypot(a.midpoint(b) * w)
            .hypot(a.midpoint(-b) * w / 3.0_f64.sqrt());
    }
    rms
}

fn average(times: Option<&[f64]>, values: &[f64], scale: f64) -> f64 {
    let mut sum = 0.0;
    let mut correction = 0.0;
    for (i, &value) in values.iter().enumerate() {
        let v = value / scale;
        let term = if let Some(t) = times {
            // Each endpoint contributes half its adjacent intervals. Sum these
            // individually to retain small terms between large opposite signs.
            let start = t[i.saturating_sub(1)];
            let end = t[(i + 1).min(t.len() - 1)];
            let weight = (end - start) / (t[t.len() - 1] - t[0]);
            if weight.is_normal() {
                v * weight * 0.5
            } else {
                // sqrt(dt)/sqrt(T) stays representable even if dt/T underflows.
                let w = root_duration(start, end) / root_duration(t[0], t[t.len() - 1]);
                v * w * w * 0.5
            }
        } else {
            v / values.len() as f64
        };
        add_compensated(&mut sum, &mut correction, term);
    }
    sum + correction
}

fn root_duration(start: f64, end: f64) -> f64 {
    let dt = end - start;
    if dt.is_finite() {
        dt.sqrt()
    } else {
        // Finite endpoints can still span more than f64::MAX.
        (-start).sqrt().hypot(end.sqrt())
    }
}

fn add_compensated(sum: &mut f64, correction: &mut f64, term: f64) {
    let next = *sum + term;
    *correction += if sum.abs() >= term.abs() {
        (*sum - next) + term
    } else {
        (term - next) + *sum
    };
    *sum = next;
}

struct Node<'a> {
    name: &'a str,
    index: usize,
}

impl<'a> Node<'a> {
    fn resolve(circuit: Option<&Circuit>, name: &'a str) -> Result<Self> {
        let index = match circuit {
            Some(circuit) => circuit
                .get_node_index(name)
                .ok_or_else(|| SpicError::NodeNotFound(name.to_string()))?,
            // Without a node table the caller supplies one anonymous signal.
            None => usize::from(name != "0"),
        };
        Ok(Self { name, index })
    }

    fn read<T: Copy + Default>(&self, row: &[T], sample: usize) -> Result<T> {
        if self.index == 0 {
            return Ok(T::default());
        }
        row.get(self.index - 1).copied().ok_or_else(|| {
            SpicError::Analysis(format!(
                "missing voltage for node '{}' at sample {sample}",
                self.name
            ))
        })
    }
}

pub(crate) fn node_trace(
    circuit: &Circuit,
    voltages: &[DVector<f64>],
    node: &str,
) -> Result<Vec<f64>> {
    let node = VoltageProbe::parse(Some(circuit), node)?;
    voltages
        .iter()
        .enumerate()
        .map(|(sample, row)| node.read(row.as_slice(), sample))
        .collect()
}

struct VoltageProbe<'a> {
    positive: Node<'a>,
    negative: Node<'a>,
}

impl<'a> VoltageProbe<'a> {
    fn parse(circuit: Option<&Circuit>, expr: &'a str) -> Result<Self> {
        let expr = expr.trim();
        let invalid =
            || SpicError::Analysis(format!("expected a node, V(node), or V(a,b), got '{expr}'"));
        let (positive, negative) = if let Some((function, args)) = expr.split_once('(') {
            if !function.trim().eq_ignore_ascii_case("v") {
                return Err(invalid());
            }
            let args = args.strip_suffix(')').ok_or_else(invalid)?;
            args.split_once(',').unwrap_or((args, "0"))
        } else {
            (expr, "0")
        };

        let positive = positive.trim();
        let negative = negative.trim();
        for name in [positive, negative] {
            if name.is_empty()
                || name.contains(['(', ')', ','])
                || name.contains(char::is_whitespace)
            {
                return Err(invalid());
            }
        }
        if circuit.is_none() && positive != "0" && negative != "0" {
            return Err(SpicError::Analysis(
                "differential voltage measurements require a circuit".into(),
            ));
        }
        Ok(Self {
            positive: Node::resolve(circuit, positive)?,
            negative: Node::resolve(circuit, negative)?,
        })
    }

    fn read<T>(&self, row: &[T], sample: usize) -> Result<T>
    where
        T: Copy + Default + std::ops::Sub<Output = T>,
    {
        Ok(self.positive.read(row, sample)? - self.negative.read(row, sample)?)
    }

    fn trace(&self, result: &TransientResult) -> Result<Vec<f64>> {
        result
            .voltages
            .iter()
            .enumerate()
            .map(|(i, row)| self.read(row.as_slice(), i))
            .collect()
    }
}

enum Samples<'a> {
    Transient(&'a TransientResult),
    Ac(&'a [ACResult]),
}

impl Samples<'_> {
    fn evaluate(&self, circuit: Option<&Circuit>, measurement: &Measurement) -> Result<f64> {
        let kind = &measurement.measure_type;
        let expr = match kind {
            MeasureType::Delay { trigger, target } => {
                return trigger.delay_to(target, circuit, self);
            }
            MeasureType::When { condition, find } => {
                return condition.evaluate(circuit, self, find.as_deref());
            }
            MeasureType::FindWhen {
                expr,
                condition,
                edge,
            } => {
                let (probe, options) = voltage_probe(condition.trim())?;
                let mut crossing = directive::crossing(probe, options)?;
                crossing.edge = *edge;
                return crossing.evaluate(circuit, self, Some(expr));
            }
            MeasureType::Rise { count, threshold } | MeasureType::Fall { count, threshold } => {
                let edge = if matches!(kind, MeasureType::Rise { .. }) {
                    Edge::Rising
                } else {
                    Edge::Falling
                };
                return Crossing {
                    probe: measurement.expr.clone(),
                    threshold: *threshold,
                    edge,
                    count: Some(*count),
                    delay: None,
                }
                .evaluate(circuit, self, None);
            }
            MeasureType::FindAt { expr, .. } => expr,
            _ => &measurement.expr,
        };
        self.measure(&VoltageProbe::parse(circuit, expr)?, kind)
    }

    fn measure(&self, probe: &VoltageProbe<'_>, kind: &MeasureType) -> Result<f64> {
        match self {
            Self::Transient(result) => {
                let mut values = probe.trace(result)?;
                let times = &result.time_points;
                match kind {
                    MeasureType::Window {
                        statistic,
                        from,
                        to,
                    } => statistic.measure(times, &mut values, *from, *to),
                    _ => measure_trace(kind, Some(times), &values),
                }
            }
            Self::Ac(results) => {
                if !matches!(kind, MeasureType::Max | MeasureType::Min) {
                    return Err(SpicError::Analysis(
                        "AC measurements support only minimum and maximum voltage magnitude".into(),
                    ));
                }
                let values = results
                    .iter()
                    .enumerate()
                    .map(|(i, sample)| {
                        if !sample.frequency.is_finite()
                            || sample.frequency < 0.0
                            || !sample.omega.is_finite()
                            || sample.omega < 0.0
                        {
                            return Err(SpicError::Analysis(format!(
                                "invalid AC frequency at sample {i}"
                            )));
                        }
                        // Preserve phase cancellation by subtracting the complex
                        // phasors before taking the magnitude.
                        Ok(probe.read(sample.voltages.as_slice(), i)?.norm())
                    })
                    .collect::<Result<Vec<_>>>()?;
                measure_trace(kind, None, &values)
            }
        }
    }
}

pub struct MeasureEvaluator {
    pub measurements: Vec<Measurement>,
    pub results: HashMap<String, f64>,
}

impl Default for MeasureEvaluator {
    fn default() -> Self {
        Self::new()
    }
}

impl MeasureEvaluator {
    pub fn new() -> Self {
        Self {
            measurements: Vec::new(),
            results: HashMap::new(),
        }
    }

    pub fn add_measurement(&mut self, measurement: Measurement) {
        self.measurements.push(measurement);
    }

    /// Evaluate an unnamed single-signal trace, skipping unsupported requests.
    /// Use [Self::evaluate_transient_with_circuit] for named or differential signals.
    pub fn evaluate_transient(&mut self, result: &TransientResult) -> Vec<MeasureResult> {
        self.evaluate(None, Samples::Transient(result))
            .unwrap_or_default()
    }

    /// Evaluate bare node names, V(node), and signed differences V(a,b).
    /// A failed request clears the result cache without publishing partial data.
    pub fn evaluate_transient_with_circuit(
        &mut self,
        circuit: &Circuit,
        result: &TransientResult,
    ) -> Result<Vec<MeasureResult>> {
        self.evaluate(Some(circuit), Samples::Transient(result))
    }

    /// Measure the minimum or maximum magnitude of one unnamed AC signal.
    /// Unsupported requests are skipped. Multiple columns require
    /// [Self::evaluate_ac_with_circuit] to resolve node references.
    pub fn evaluate_ac(&mut self, results: &[ACResult]) -> Vec<MeasureResult> {
        self.evaluate(None, Samples::Ac(results))
            .unwrap_or_default()
    }

    /// Measure the minimum or maximum recorded voltage magnitude across an AC
    /// sweep. Bare nodes and V(node) are ground-referenced. V(a,b) measures
    /// the magnitude of the complex difference. No peaks are interpolated.
    /// A failed request clears the result cache without publishing partial data.
    pub fn evaluate_ac_with_circuit(
        &mut self,
        circuit: &Circuit,
        results: &[ACResult],
    ) -> Result<Vec<MeasureResult>> {
        self.evaluate(Some(circuit), Samples::Ac(results))
    }

    fn evaluate(
        &mut self,
        circuit: Option<&Circuit>,
        samples: Samples<'_>,
    ) -> Result<Vec<MeasureResult>> {
        self.results.clear();
        let (analysis, single_signal) = match samples {
            Samples::Transient(result) => (
                AnalysisKind::Tran,
                result.voltages.iter().all(|v| v.len() == 1),
            ),
            Samples::Ac(results) => (
                AnalysisKind::Ac,
                results.iter().all(|r| r.voltages.len() == 1),
            ),
        };
        if circuit.is_none() && !single_signal {
            return Ok(Vec::new());
        }
        let mut measurements = Vec::new();
        for meas in &self.measurements {
            if meas.analysis_type != analysis {
                continue;
            }
            let value = match samples.evaluate(circuit, meas) {
                Ok(value) => value,
                Err(_) if circuit.is_none() => continue,
                Err(error) => return Err(error),
            };
            measurements.push(MeasureResult {
                name: meas.name.clone(),
                value,
                measure_type: meas.measure_type.clone(),
            });
        }
        self.results
            .extend(measurements.iter().map(|m| (m.name.clone(), m.value)));
        Ok(measurements)
    }

    pub fn get_result(&self, name: &str) -> Option<f64> {
        self.results.get(name).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nalgebra::DVector;

    #[test]
    fn test_compute_rms() {
        let mut evaluator = MeasureEvaluator::new();
        evaluator.add_measurement(Measurement::new_rms("v_rms", "V(out)"));

        let result = TransientResult {
            time_points: vec![0.0, 1.0, 2.0, 3.0, 4.0],
            voltages: vec![
                DVector::from_vec(vec![1.0]),
                DVector::from_vec(vec![1.0]),
                DVector::from_vec(vec![1.0]),
                DVector::from_vec(vec![1.0]),
                DVector::from_vec(vec![1.0]),
            ],
        };

        let measurements = evaluator.evaluate_transient(&result);
        assert_eq!(measurements[0].value, 1.0);
    }

    #[test]
    fn test_compute_max() {
        let mut evaluator = MeasureEvaluator::new();
        evaluator.add_measurement(Measurement::new_max("v_max", "V(out)"));

        let result = TransientResult {
            time_points: vec![0.0, 1.0, 2.0],
            voltages: vec![
                DVector::from_vec(vec![1.0]),
                DVector::from_vec(vec![5.0]),
                DVector::from_vec(vec![3.0]),
            ],
        };

        let measurements = evaluator.evaluate_transient(&result);
        assert_eq!(measurements.first().unwrap().value, 5.0);
    }

    #[test]
    fn test_compute_pp() {
        let mut evaluator = MeasureEvaluator::new();
        evaluator.add_measurement(Measurement::new_pp("v_pp", "V(out)"));

        let result = TransientResult {
            time_points: vec![0.0, 1.0, 2.0],
            voltages: vec![
                DVector::from_vec(vec![-3.0]),
                DVector::from_vec(vec![2.0]),
                DVector::from_vec(vec![-1.0]),
            ],
        };

        let measurements = evaluator.evaluate_transient(&result);
        assert_eq!(measurements.first().unwrap().value, 5.0);
    }
}
