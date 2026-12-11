use crate::circuit::Circuit;
use crate::solver::MNAMatrix;
use crate::Result;
use std::collections::HashMap;

#[derive(Debug, Clone)]
pub struct MonteCarloResult {
    pub runs: usize,
    pub mean: f64,
    pub std_dev: f64,
    pub min: f64,
    pub max: f64,
    pub yield_percent: f64,
    pub histogram: Vec<HistogramBin>,
    pub output_name: String,
}

#[derive(Debug, Clone)]
pub struct HistogramBin {
    pub low: f64,
    pub high: f64,
    pub count: usize,
}

#[derive(Debug, Clone)]
pub struct WorstCaseResult {
    pub best_case: HashMap<String, f64>,
    pub worst_case: HashMap<String, f64>,
    pub best_value: f64,
    pub worst_value: f64,
    pub output_name: String,
}

pub struct MonteCarloAnalysis {
    pub runs: usize,
    pub tolerance: f64,
}

impl Default for MonteCarloAnalysis {
    fn default() -> Self {
        Self::new()
    }
}

impl MonteCarloAnalysis {
    pub fn new() -> Self {
        Self {
            runs: 100,
            tolerance: 0.1,
        }
    }

    pub fn with_runs(mut self, runs: usize) -> Self {
        self.runs = runs;
        self
    }

    pub fn with_tolerance(mut self, tolerance: f64) -> Self {
        self.tolerance = tolerance;
        self
    }

    pub fn run(
        &self,
        circuit: &mut Circuit,
        output_node: &str,
        limit: Option<f64>,
    ) -> Result<MonteCarloResult> {
        let has_live_references = MNAMatrix::validate_dc_references(circuit)?;
        let mut values = Vec::with_capacity(self.runs);
        let mut sum = 0.0;
        let mut sum_sq = 0.0;
        let mut min = f64::MAX;
        let mut max = f64::MIN;

        let base_values: Vec<f64> = circuit.elements().iter().map(|e| e.get_value()).collect();

        for _i in 0..self.runs {
            for (idx, elem) in circuit.elements_mut().iter_mut().enumerate() {
                let base = base_values[idx];
                let variation = 1.0 + self.tolerance * (2.0 * fast_random() - 1.0);
                elem.set_value(base * variation);
            }

            let mut mna = MNAMatrix::stamp_dc(circuit);
            let solution = mna.solve_dc();
            for (elem, &value) in circuit.elements_mut().iter_mut().zip(&base_values) {
                elem.set_value(value);
            }

            let solution = if has_live_references {
                Some(solution?)
            } else {
                solution.ok()
            };
            if let Some(solution) = solution {
                let output_idx = circuit
                    .get_node_index(output_node)
                    .unwrap_or(0)
                    .saturating_sub(1);
                if output_idx < solution.len() {
                    let val = solution[output_idx];
                    values.push(val);
                    sum += val;
                    sum_sq += val * val;
                    if val < min {
                        min = val;
                    }
                    if val > max {
                        max = val;
                    }
                }
            }
        }

        let mean = sum / self.runs as f64;
        let variance = (sum_sq / self.runs as f64) - (mean * mean);
        let std_dev = variance.sqrt().max(0.0);

        let yield_percent = if let Some(lim) = limit {
            let pass_count = values.iter().filter(|&&v| v <= lim).count();
            (pass_count as f64 / self.runs as f64) * 100.0
        } else {
            100.0
        };

        let histogram = self.compute_histogram(&values, 10);

        Ok(MonteCarloResult {
            runs: self.runs,
            mean,
            std_dev,
            min,
            max,
            yield_percent,
            histogram,
            output_name: output_node.to_string(),
        })
    }

    fn compute_histogram(&self, values: &[f64], bins: usize) -> Vec<HistogramBin> {
        if values.is_empty() {
            return vec![];
        }

        let min = values.iter().cloned().fold(f64::MAX, f64::min);
        let max = values.iter().cloned().fold(f64::MIN, f64::max);

        if (max - min).abs() < 1e-12 {
            return vec![HistogramBin {
                low: min,
                high: max,
                count: values.len(),
            }];
        }

        let bin_width = (max - min) / bins as f64;
        let mut histogram = Vec::with_capacity(bins);

        for i in 0..bins {
            let low = min + bin_width * i as f64;
            let high = min + bin_width * (i + 1) as f64;
            let count = values
                .iter()
                .filter(|&&v| v >= low && (i == bins - 1 || v < high))
                .count();
            histogram.push(HistogramBin { low, high, count });
        }

        histogram
    }
}

pub struct WorstCaseAnalysis {
    pub tolerance: f64,
}

impl Default for WorstCaseAnalysis {
    fn default() -> Self {
        Self::new()
    }
}

impl WorstCaseAnalysis {
    pub fn new() -> Self {
        Self { tolerance: 0.1 }
    }

    pub fn with_tolerance(mut self, tolerance: f64) -> Self {
        self.tolerance = tolerance;
        self
    }

    pub fn run(&self, circuit: &mut Circuit, output_node: &str) -> Result<WorstCaseResult> {
        let has_live_references = MNAMatrix::validate_dc_references(circuit)?;
        let num_elements = circuit.elements().len();
        let mut best_params = HashMap::new();
        let mut worst_params = HashMap::new();
        let mut best_value = f64::MAX;
        let mut worst_value = f64::MIN;

        let base_values: Vec<f64> = circuit.elements().iter().map(|e| e.get_value()).collect();
        let element_names: Vec<String> = circuit
            .elements()
            .iter()
            .map(|e| e.get_name().to_string())
            .collect();

        for i in 0..num_elements {
            let mut best_val = f64::MAX;
            let mut worst_val = f64::MIN;
            let mut best_variation = 0.0;
            let mut worst_variation = 0.0;

            for &variation in &[-1.0, 1.0] {
                let new_value = base_values[i] * (1.0 + self.tolerance * variation);
                circuit.elements_mut()[i].set_value(new_value);

                let mut mna = MNAMatrix::stamp_dc(circuit);
                let solution = match mna.solve_dc() {
                    Ok(solution) => Some(solution),
                    Err(error) if has_live_references => {
                        circuit.elements_mut()[i].set_value(base_values[i]);
                        return Err(error);
                    }
                    Err(_) => None,
                };
                if let Some(solution) = solution {
                    let output_idx = circuit
                        .get_node_index(output_node)
                        .unwrap_or(0)
                        .saturating_sub(1);
                    if output_idx < solution.len() {
                        let val = solution[output_idx];
                        if val < best_val {
                            best_val = val;
                            best_variation = variation;
                        }
                        if val > worst_val {
                            worst_val = val;
                            worst_variation = variation;
                        }
                    }
                }
            }

            circuit.elements_mut()[i].set_value(base_values[i]);

            let best_param_val = base_values[i] * (1.0 + self.tolerance * best_variation);
            let worst_param_val = base_values[i] * (1.0 + self.tolerance * worst_variation);

            best_params.insert(element_names[i].clone(), best_param_val);
            worst_params.insert(element_names[i].clone(), worst_param_val);

            if best_val < best_value {
                best_value = best_val;
            }
            if worst_val > worst_value {
                worst_value = worst_val;
            }
        }

        Ok(WorstCaseResult {
            best_case: best_params,
            worst_case: worst_params,
            best_value,
            worst_value,
            output_name: output_node.to_string(),
        })
    }
}

fn fast_random() -> f64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .subsec_nanos();
    ((nanos as u64 * 1103515245 + 12345) % (1 << 31)) as f64 / (1 << 31) as f64
}

pub fn parse_monte_carlo_directive(line: &str) -> Option<(usize, f64)> {
    let parts: Vec<&str> = line.split_whitespace().collect();

    if parts.len() >= 2 && parts[0].to_uppercase() == ".MONTE" {
        let runs = parts.get(1).and_then(|s| s.parse().ok()).unwrap_or(100);
        let tolerance = parts.get(2).and_then(|s| s.parse().ok()).unwrap_or(0.1);
        return Some((runs, tolerance));
    }
    None
}

pub fn parse_wcase_directive(line: &str) -> Option<f64> {
    let parts: Vec<&str> = line.split_whitespace().collect();

    if parts.len() >= 2 && parts[0].to_uppercase() == ".WCASE" {
        return parts.get(1).and_then(|s| s.parse().ok());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_monte_carlo_directive() {
        let result = parse_monte_carlo_directive(".MONTE 100 0.05");
        assert!(result.is_some());
        let (runs, tol) = result.unwrap();
        assert_eq!(runs, 100);
        assert!((tol - 0.05).abs() < 1e-6);
    }

    #[test]
    fn test_parse_wcase_directive() {
        let result = parse_wcase_directive(".WCASE 0.1");
        assert!(result.is_some());
        assert!((result.unwrap() - 0.1).abs() < 1e-6);
    }
}
