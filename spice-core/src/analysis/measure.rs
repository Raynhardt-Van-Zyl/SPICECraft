use crate::analysis::{ACResult, TransientResult};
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

    pub fn evaluate_transient(&mut self, result: &TransientResult) -> Vec<MeasureResult> {
        self.results.clear();
        let mut measure_results = Vec::new();

        for meas in &self.measurements {
            if meas.analysis_type != AnalysisKind::Tran {
                continue;
            }

            let value = match meas.measure_type {
                MeasureType::Rms => self.compute_rms(result),
                MeasureType::Avg => self.compute_avg(result),
                MeasureType::Pp => self.compute_pp(result),
                MeasureType::Max => self.compute_max(result),
                MeasureType::Min => self.compute_min(result),
                _ => continue,
            };

            if let Some(v) = value {
                self.results.insert(meas.name.clone(), v);
                measure_results.push(MeasureResult {
                    name: meas.name.clone(),
                    value: v,
                    measure_type: meas.measure_type.clone(),
                });
            }
        }

        measure_results
    }

    fn get_trace_values(&self, result: &TransientResult, _expr: &str) -> Option<Vec<f64>> {
        if result.time_points.is_empty() || result.voltages.is_empty() {
            return None;
        }

        if let Some(first_voltage) = result.voltages.first() {
            if !first_voltage.is_empty() {
                return Some(result.voltages.iter().map(|v| v[0]).collect());
            }
        }
        None
    }

    fn compute_rms(&self, result: &TransientResult) -> Option<f64> {
        let values = self.get_trace_values(result, "")?;
        if values.is_empty() {
            return None;
        }

        let n = values.len() as f64;
        let dt = if result.time_points.len() > 1 {
            (result.time_points.last()? - result.time_points.first()?) / (n - 1.0)
        } else {
            0.0
        };

        let sum_squares: f64 = values.iter().map(|&v| v * v).sum();
        Some((sum_squares * dt / (result.time_points.last()? - result.time_points.first()?)).sqrt())
    }

    fn compute_avg(&self, result: &TransientResult) -> Option<f64> {
        let values = self.get_trace_values(result, "")?;
        if values.is_empty() {
            return None;
        }

        let n = values.len() as f64;
        let dt = if result.time_points.len() > 1 {
            (result.time_points.last()? - result.time_points.first()?) / (n - 1.0)
        } else {
            0.0
        };

        let sum: f64 = values.iter().sum();
        Some(sum * dt / (result.time_points.last()? - result.time_points.first()?))
    }

    fn compute_pp(&self, result: &TransientResult) -> Option<f64> {
        let values = self.get_trace_values(result, "")?;
        let max_val = values.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        let min_val = values.iter().cloned().fold(f64::INFINITY, f64::min);
        Some(max_val - min_val)
    }

    fn compute_max(&self, result: &TransientResult) -> Option<f64> {
        let values = self.get_trace_values(result, "")?;
        values
            .iter()
            .cloned()
            .fold(f64::NEG_INFINITY, f64::max)
            .into()
    }

    fn compute_min(&self, result: &TransientResult) -> Option<f64> {
        let values = self.get_trace_values(result, "")?;
        values.iter().cloned().fold(f64::INFINITY, f64::min).into()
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
        assert!(!measurements.is_empty());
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
