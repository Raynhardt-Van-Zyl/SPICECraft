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
    FindWhen {
        expr: String,
        condition: String,
        edge: Edge,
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

// Evaluate a single trace. With timestamps, the samples define a piecewise
// linear function. Without them each sample has equal statistical weight.
pub(crate) fn measure_trace(
    kind: &MeasureType,
    times: Option<&[f64]>,
    values: &[f64],
) -> Result<f64> {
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
        if t.len() < 2 && matches!(kind, MeasureType::Avg | MeasureType::Rms) {
            return Err(SpicError::Analysis(
                "transient average and RMS require a nonzero time interval".into(),
            ));
        }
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

pub(crate) fn node_trace(
    circuit: &Circuit,
    voltages: &[DVector<f64>],
    node: &str,
) -> Result<Vec<f64>> {
    let index = circuit
        .get_node_index(node)
        .ok_or_else(|| SpicError::NodeNotFound(node.to_string()))?;
    if index == 0 {
        return Ok(vec![0.0; voltages.len()]);
    }
    voltages
        .iter()
        .enumerate()
        .map(|(sample, row)| {
            row.get(index - 1).copied().ok_or_else(|| {
                SpicError::Analysis(format!(
                    "missing voltage for node '{node}' at sample {sample}"
                ))
            })
        })
        .collect()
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

    /// Evaluate an unnamed single-signal trace. Multiple columns require
    /// [Self::evaluate_transient_with_circuit] to resolve node references.
    pub fn evaluate_transient(&mut self, result: &TransientResult) -> Vec<MeasureResult> {
        self.results.clear();
        if !result.voltages.iter().all(|row| row.len() == 1) {
            return Vec::new();
        }
        let values = result.voltages.iter().map(|v| v[0]).collect::<Vec<_>>();
        let mut measurements = Vec::new();
        for meas in &self.measurements {
            if meas.analysis_type == AnalysisKind::Tran {
                if let Ok(value) =
                    measure_trace(&meas.measure_type, Some(&result.time_points), &values)
                {
                    self.results.insert(meas.name.clone(), value);
                    measurements.push(MeasureResult {
                        name: meas.name.clone(),
                        value,
                        measure_type: meas.measure_type.clone(),
                    });
                }
            }
        }
        measurements
    }

    /// Evaluate transient measurements using bare node names or V(node).
    /// A failed request clears the result cache without publishing partial data.
    pub fn evaluate_transient_with_circuit(
        &mut self,
        circuit: &Circuit,
        result: &TransientResult,
    ) -> Result<Vec<MeasureResult>> {
        self.results.clear();
        let mut measurements = Vec::new();
        for meas in &self.measurements {
            if meas.analysis_type != AnalysisKind::Tran {
                continue;
            }
            let expr = meas.expr.trim();
            let node = expr
                .strip_prefix("V(")
                .or_else(|| expr.strip_prefix("v("))
                .and_then(|s| s.strip_suffix(')'))
                .unwrap_or(expr)
                .trim();
            let values = node_trace(circuit, &result.voltages, node)?;
            let value = measure_trace(&meas.measure_type, Some(&result.time_points), &values)?;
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

    pub fn evaluate_ac(&mut self, results: &[ACResult]) -> Vec<MeasureResult> {
        self.results.clear();
        let mut measure_results = Vec::new();

        for meas in &self.measurements {
            if meas.analysis_type != AnalysisKind::Ac {
                continue;
            }

            if matches!(meas.measure_type, MeasureType::Max | MeasureType::Min) {
                let values: Vec<f64> = results.iter().map(|r| r.voltages[0].norm()).collect();
                let value = match meas.measure_type {
                    MeasureType::Max => values.iter().cloned().fold(f64::NEG_INFINITY, f64::max),
                    MeasureType::Min => values.iter().cloned().fold(f64::INFINITY, f64::min),
                    _ => continue,
                };

                self.results.insert(meas.name.clone(), value);
                measure_results.push(MeasureResult {
                    name: meas.name.clone(),
                    value,
                    measure_type: meas.measure_type.clone(),
                });
            }
        }

        measure_results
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
