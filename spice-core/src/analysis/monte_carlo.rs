use super::dc::{perturb_dc_voltage, solve_dc_voltage, validate_dc_trial_value};
use super::SweepExecutor;
use crate::{
    circuit::Circuit,
    netlist::{assemble_document, NetlistDocument},
    solver::MNAMatrix,
    Result, SpicError,
};
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq)]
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

/// A reproducible DC run, with statistics computed in trial order.
#[derive(Debug, Clone, PartialEq)]
pub struct SeededMonteCarloResult {
    pub seed: u64,
    pub tolerance: f64,
    /// Inclusive upper voltage limit for yield. Without a limit yield is 100%.
    pub limit: Option<f64>,
    /// Signed node voltages in volts, indexed by zero-based trial number.
    pub voltages: Vec<f64>,
    pub summary: MonteCarloResult,
}

#[derive(Debug, Clone, PartialEq)]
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

    /// Run with a new random seed. The result does not contain the seed. Use
    /// [`Self::run_with_random_seed`] to repeat the trials later. Returns the
    /// first sample error after restoring the circuit's nominal values.
    pub fn run(
        &self,
        circuit: &mut Circuit,
        output_node: &str,
        limit: Option<f64>,
    ) -> Result<MonteCarloResult> {
        let values = self.samples(circuit, output_node, limit, random_seed(), None)?;
        self.summarize(output_node, limit, &values)
    }

    /// Draw one random seed for the whole run and return it with every trial.
    /// [`Self::run_seeded`] with this seed gives the same trials.
    pub fn run_with_random_seed(
        &self,
        circuit: &mut Circuit,
        output_node: &str,
        limit: Option<f64>,
    ) -> Result<SeededMonteCarloResult> {
        self.run_seeded(circuit, output_node, limit, random_seed())
    }

    /// Run seeded DC trials on the caller thread. For parallel trials use
    /// [`SimulationSession::run_seeded_monte_carlo`](crate::engine::SimulationSession::run_seeded_monte_carlo).
    ///
    /// Each trial starts at nominal values. The multiplier is
    /// `1 + tolerance * (2 * u - 1)` with finite nonnegative fractional tolerance.
    /// For trial `t` and assembled element `i` (both zero-based), `u` is the high
    /// 53 bits of SplitMix64 output `t * element_count + i` divided by 2^53,
    /// starting from `seed`. Every element occupies a slot, even a fixed device.
    ///
    /// As in [`Self::run`], this varies R, C, L and signed independent DC source
    /// values via the element scalar interface. Source pins stay in their
    /// declared order. Model parameters, controlled gains, waveforms and AC
    /// settings stay fixed. Custom elements participate through `get_value`
    /// and `set_value`. The first trial error is returned after restoration.
    pub fn run_seeded(
        &self,
        circuit: &mut Circuit,
        output_node: &str,
        limit: Option<f64>,
        seed: u64,
    ) -> Result<SeededMonteCarloResult> {
        self.run_seeded_with_executor(circuit, output_node, limit, seed, None)
    }

    pub(crate) fn run_seeded_with_executor(
        &self,
        circuit: &mut Circuit,
        output_node: &str,
        limit: Option<f64>,
        seed: u64,
        parallel: Option<(&NetlistDocument, &SweepExecutor)>,
    ) -> Result<SeededMonteCarloResult> {
        if !self.tolerance.is_finite() || self.tolerance < 0.0 {
            return Err(SpicError::Analysis(
                "Monte Carlo tolerance must be finite and nonnegative".into(),
            ));
        }
        let voltages = self.samples(circuit, output_node, limit, seed, parallel)?;
        Ok(SeededMonteCarloResult {
            seed,
            tolerance: self.tolerance,
            limit,
            summary: self.summarize(output_node, limit, &voltages)?,
            voltages,
        })
    }

    fn samples(
        &self,
        circuit: &mut Circuit,
        output_node: &str,
        limit: Option<f64>,
        seed: u64,
        parallel: Option<(&NetlistDocument, &SweepExecutor)>,
    ) -> Result<Vec<f64>> {
        if self.runs == 0 {
            return Err(SpicError::Analysis(
                "Monte Carlo analysis requires at least one run".into(),
            ));
        }
        let node = circuit
            .get_node_index(output_node)
            .ok_or_else(|| SpicError::NodeNotFound(output_node.into()))?;
        MNAMatrix::validate_dc_references(circuit)?;
        if limit.is_some_and(|v| !v.is_finite()) {
            return Err(SpicError::Analysis(
                "Monte Carlo yield limit must be finite".into(),
            ));
        }
        let mut values = Vec::new();
        values
            .try_reserve_exact(self.runs)
            .map_err(|_| SpicError::Analysis("cannot allocate Monte Carlo samples".into()))?;
        let base_values: Vec<f64> = circuit.elements().iter().map(|e| e.get_value()).collect();
        let sample = |circuit: &mut Circuit, trial_values: &mut Vec<f64>, trial: usize| {
            trial_values.clear();
            for (i, (elem, &base)) in circuit.elements().iter().zip(&base_values).enumerate() {
                let u = seeded_uniform(seed, trial, base_values.len(), i);
                let variation = 1.0 + self.tolerance * (2.0 * u - 1.0);
                trial_values.push(validate_dc_trial_value(elem.as_ref(), base * variation)?);
            }
            set_values(circuit, trial_values);
            let voltage = solve_dc_voltage(circuit, node);
            set_values(circuit, &base_values);
            voltage
        };

        if let Some((document, executor)) = parallel {
            // The session supplies the unchanged document that built this
            // circuit. Each job reuses its private circuit after restoration.
            // solve_dc_voltage creates a fresh bias and solver for every trial.
            values.resize(self.runs, 0.);
            executor.fill_indexed_trials(
                &mut values,
                || {
                    Ok((
                        assemble_document(document)?.circuit,
                        Vec::with_capacity(base_values.len()),
                    ))
                },
                |(local, scratch), trial| sample(local, scratch, trial),
            )?;
        } else {
            let mut scratch = Vec::with_capacity(base_values.len());
            for trial in 0..self.runs {
                values.push(sample(circuit, &mut scratch, trial)?);
            }
        }
        Ok(values)
    }

    fn summarize(
        &self,
        output_node: &str,
        limit: Option<f64>,
        values: &[f64],
    ) -> Result<MonteCarloResult> {
        let (min, max) = values.iter().fold((f64::MAX, f64::MIN), |(min, max), &v| {
            (min.min(v), max.max(v))
        });
        let (mean, std_dev) = Self::mean_and_std_dev(values, min.abs().max(max.abs()))?;

        let yield_percent = if let Some(lim) = limit {
            let pass_count = values.iter().filter(|&&v| v <= lim).count();
            (pass_count as f64 / self.runs as f64) * 100.0
        } else {
            100.0
        };

        let histogram = Self::compute_histogram(values, min, max, 10);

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

    fn mean_and_std_dev(values: &[f64], scale: f64) -> Result<(f64, f64)> {
        if scale == 0.0 {
            return Ok((0.0, 0.0));
        }

        let count = values.len() as f64;
        // Dividing by count bounds the sum without scaling small samples by the
        // largest one. Fall back to normalization for tiny samples or rounding overflow.
        let mean = compensated_scaled_sum(values, count)
            .or_else(|| {
                compensated_scaled_sum(values, scale)
                    .map(|sum| (sum / count).clamp(-1.0, 1.0) * scale)
            })
            .ok_or_else(|| {
                SpicError::Analysis("Monte Carlo mean cannot be represented reliably".into())
            })?
            .clamp(-scale, scale);
        let normalized_mean = mean / scale;
        let variance = compensated_sum(
            values
                .iter()
                .map(|value| (value / scale - normalized_mean).powi(2)),
        ) / count;
        Ok((mean, variance.sqrt().min(1.0) * scale))
    }

    fn compute_histogram(values: &[f64], min: f64, max: f64, bins: usize) -> Vec<HistogramBin> {
        if max - min < 1e-12 {
            return vec![HistogramBin {
                low: min,
                high: max,
                count: values.len(),
            }];
        }

        let edge = |index| {
            let fraction = index as f64 / bins as f64;
            if min < 0.0 && max > 0.0 {
                // Opposite signs can overflow a direct max - min subtraction.
                min * (1.0 - fraction) + max * fraction
            } else {
                (max - min).mul_add(fraction, min).clamp(min, max)
            }
        };
        let mut histogram = Vec::with_capacity(bins);

        for i in 0..bins {
            let low = edge(i);
            let high = edge(i + 1);
            let count = values
                .iter()
                .filter(|&&v| v >= low && (i == bins - 1 || v < high))
                .count();
            histogram.push(HistogramBin { low, high, count });
        }

        histogram
    }
}

fn compensated_scaled_sum(values: &[f64], divisor: f64) -> Option<f64> {
    let scaled = values.iter().map(|&value| value / divisor);
    if values
        .iter()
        .zip(scaled.clone())
        .any(|(&value, term)| value != 0.0 && term.abs() < f64::MIN_POSITIVE)
    {
        return None;
    }
    let sum = compensated_sum(scaled);
    sum.is_finite().then_some(sum)
}

fn compensated_sum(values: impl Iterator<Item = f64>) -> f64 {
    let (mut sum, mut correction) = (0.0_f64, 0.0);
    for value in values {
        let next = sum + value;
        // The larger operand retains its leading bits, so subtract it first to recover roundoff.
        correction += if sum.abs() >= value.abs() {
            (sum - next) + value
        } else {
            (value - next) + sum
        };
        sum = next;
    }
    sum + correction
}

fn set_values(circuit: &mut Circuit, values: &[f64]) {
    for (element, &value) in circuit.elements_mut().iter_mut().zip(values) {
        element.set_value(value);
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

    /// Change one element at a time to find the end of its range that gives the
    /// lower and the higher output. Then solve both sets: `best_value` is the
    /// output with every value of `best_case`, `worst_value` with `worst_case`.
    ///
    /// These are the exact limits only if the output always rises or always
    /// falls with each value, whatever the others are. Otherwise a value inside
    /// the ranges or another combination can give more. Compare with
    /// [`MonteCarloAnalysis`] in doubt. Values with the same name share an entry.
    ///
    /// Returns the first trial error after restoring the nominal values.
    pub fn run(&self, circuit: &mut Circuit, output_node: &str) -> Result<WorstCaseResult> {
        if circuit.elements().is_empty() {
            return Err(SpicError::Analysis(
                "worst-case analysis requires at least one circuit element".into(),
            ));
        }
        let node = circuit
            .get_node_index(output_node)
            .ok_or_else(|| SpicError::NodeNotFound(output_node.into()))?;
        MNAMatrix::validate_dc_references(circuit)?;
        let mut best_params = HashMap::new();
        let mut worst_params = HashMap::new();
        let base_values: Vec<f64> = circuit.elements().iter().map(|e| e.get_value()).collect();
        let element_names: Vec<String> = circuit
            .elements()
            .iter()
            .map(|e| e.get_name().to_string())
            .collect();

        let mut corners = [base_values.clone(), base_values.clone()];
        for (index, (name, &nominal)) in element_names.into_iter().zip(&base_values).enumerate() {
            let trial_values = [
                nominal * (1.0 - self.tolerance),
                nominal * (1.0 + self.tolerance),
            ];
            let voltages = perturb_dc_voltage(circuit, node, index, nominal, trial_values)?;
            let best = usize::from(voltages[1] < voltages[0]);
            let worst = usize::from(voltages[1] > voltages[0]);

            best_params.insert(name.clone(), trial_values[best]);
            worst_params.insert(name, trial_values[worst]);
            corners[0][index] = trial_values[best];
            corners[1][index] = trial_values[worst];
        }

        let mut solve = |values: &[f64]| {
            set_values(circuit, values);
            let voltage = solve_dc_voltage(circuit, node);
            set_values(circuit, &base_values);
            voltage
        };
        let best_value = solve(&corners[0])?;
        let worst_value = solve(&corners[1])?;

        Ok(WorstCaseResult {
            best_case: best_params,
            worst_case: worst_params,
            best_value,
            worst_value,
            output_name: output_node.to_string(),
        })
    }
}

// SplitMix64, with direct access to each draw in the serial stream. The
// first output mixes seed + gamma. All state arithmetic wraps modulo 2^64.
fn seeded_uniform(seed: u64, trial: usize, width: usize, element: usize) -> f64 {
    let index = (trial as u64)
        .wrapping_mul(width as u64)
        .wrapping_add(element as u64);
    let mut z = seed.wrapping_add(0x9e37_79b9_7f4a_7c15_u64.wrapping_mul(index.wrapping_add(1)));
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^= z >> 31;
    (z >> 11) as f64 / (1_u64 << 53) as f64
}

/// The standard library takes the keys of a new hash map from the system.
/// They differ for each call, even within one clock tick.
fn random_seed() -> u64 {
    use std::hash::{BuildHasher, RandomState};
    RandomState::new().hash_one(0)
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

    #[test]
    fn signed_large_observations_have_finite_aggregates_and_histogram_bounds() {
        let observations = [-1e308, 1e308];
        let (mean, std_dev) = MonteCarloAnalysis::mean_and_std_dev(&observations, 1e308).unwrap();
        assert_eq!(mean, 0.0);
        assert_eq!(std_dev, 1e308);

        let histogram = MonteCarloAnalysis::compute_histogram(&observations, -1e308, 1e308, 10);
        assert!(histogram
            .iter()
            .all(|bin| bin.low.is_finite() && bin.high.is_finite() && bin.low <= bin.high));
        assert_eq!(histogram[0].count, 1);
        assert_eq!(histogram[9].count, 1);
        assert_eq!(histogram.iter().map(|bin| bin.count).sum::<usize>(), 2);
    }

    #[test]
    fn mean_keeps_small_observations_when_wide_values_cancel() {
        let wide = 1e308;
        for small in [4.0, 4e-20] {
            for observations in [
                [wide, small, -wide],
                [wide, -wide, small],
                [small, wide, -wide],
                [small, -wide, wide],
                [-wide, small, wide],
                [-wide, wide, small],
            ] {
                let (mean, std_dev) =
                    MonteCarloAnalysis::mean_and_std_dev(&observations, wide).unwrap();
                assert!(
                    (mean / (small / 3.0) - 1.0).abs() < 1e-14,
                    "{observations:?}: {mean}"
                );
                assert!((std_dev / wide - (2.0_f64 / 3.0).sqrt()).abs() < 1e-14);
            }
        }
    }

    #[test]
    fn mean_of_tiny_equal_observations_uses_normalized_terms() {
        let smallest = f64::from_bits(1);
        assert_eq!(
            MonteCarloAnalysis::mean_and_std_dev(&[smallest; 2], smallest).unwrap(),
            (smallest, 0.0)
        );
    }
}
