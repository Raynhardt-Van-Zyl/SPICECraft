use crate::analysis::ACResult;
use crate::analysis::DCAnalysis;
use crate::circuit::Circuit;
use crate::solver::mna::require_no_live_references;
use crate::solver::MNAMatrixComplex;
use crate::Result;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ACSweepMode {
    Linear,
    Decade,
    Octave,
}

pub struct ACAnalysis {
    pub start_freq: f64,
    pub end_freq: f64,
    pub num_points: usize,
    pub sweep_mode: ACSweepMode,
}

impl ACAnalysis {
    pub fn new(start_freq: f64, end_freq: f64, num_points: usize) -> Self {
        Self {
            start_freq,
            end_freq,
            num_points,
            sweep_mode: ACSweepMode::Decade,
        }
    }

    pub fn with_sweep_mode(mut self, sweep_mode: ACSweepMode) -> Self {
        self.sweep_mode = sweep_mode;
        self
    }

    pub fn run(&self, circuit: &Circuit) -> Result<Vec<ACResult>> {
        require_no_live_references(circuit, "AC")?;
        let mut results = Vec::with_capacity(self.num_points);
        let operating_point_state = DCAnalysis::new()
            .operating_point_state(circuit)
            .ok()
            .map(|(_, state)| state);
        let frequencies = match self.sweep_mode {
            ACSweepMode::Linear => {
                linear_freq_points(self.start_freq, self.end_freq, self.num_points)
            }
            ACSweepMode::Decade => log_freq_points(self.start_freq, self.end_freq, self.num_points),
            ACSweepMode::Octave => {
                octave_freq_points(self.start_freq, self.end_freq, self.num_points)
            }
        };

        for freq in frequencies {
            let omega = 2.0 * std::f64::consts::PI * freq;

            let mut mna = if let Some(state) = &operating_point_state {
                MNAMatrixComplex::stamp_ac_operating_point(circuit, omega, state)
            } else {
                MNAMatrixComplex::stamp_ac(circuit, omega)
            };

            match mna.solve_ac() {
                Ok(solution) => {
                    let voltages = mna.node_solution(&solution);
                    let branch_currents = mna.branch_current_solution(&solution);
                    results.push(ACResult {
                        frequency: freq,
                        omega,
                        voltages,
                        branch_currents,
                    });
                }
                Err(e) => {
                    log::warn!("AC solve failed at frequency {}: {}", freq, e);
                }
            }
        }

        Ok(results)
    }
}

pub fn linear_freq_points(start: f64, end: f64, points: usize) -> Vec<f64> {
    if points <= 1 {
        return vec![start];
    }
    let step = (end - start) / (points - 1) as f64;
    (0..points).map(|i| start + step * i as f64).collect()
}

pub fn log_freq_points(start: f64, end: f64, points: usize) -> Vec<f64> {
    if points <= 1 {
        return vec![start];
    }
    let start_log = start.log10();
    let end_log = end.log10();
    let step = (end_log - start_log) / (points - 1) as f64;
    (0..points)
        .map(|i| 10.0_f64.powf(start_log + step * i as f64))
        .collect()
}

pub fn octave_freq_points(start: f64, end: f64, points: usize) -> Vec<f64> {
    if points <= 1 {
        return vec![start];
    }
    let start_log = start.log2();
    let end_log = end.log2();
    let step = (end_log - start_log) / (points - 1) as f64;
    (0..points)
        .map(|i| 2.0_f64.powf(start_log + step * i as f64))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_close(actual: f64, expected: f64) {
        assert!(
            (actual - expected).abs() < 1e-10,
            "expected {expected}, got {actual}"
        );
    }

    #[test]
    fn linear_frequency_points_include_endpoints() {
        let points = linear_freq_points(1.0, 5.0, 3);
        assert_eq!(points.len(), 3);
        assert_close(points[0], 1.0);
        assert_close(points[1], 3.0);
        assert_close(points[2], 5.0);
    }

    #[test]
    fn logarithmic_frequency_points_include_endpoints() {
        let points = log_freq_points(10.0, 1000.0, 3);
        assert_eq!(points.len(), 3);
        assert_close(points[0], 10.0);
        assert_close(points[1], 100.0);
        assert_close(points[2], 1000.0);
    }

    #[test]
    fn octave_frequency_points_include_endpoints() {
        let points = octave_freq_points(1.0, 4.0, 3);
        assert_eq!(points.len(), 3);
        assert_close(points[0], 1.0);
        assert_close(points[1], 2.0);
        assert_close(points[2], 4.0);
    }

    #[test]
    fn single_point_sweeps_return_start_frequency() {
        assert_eq!(linear_freq_points(2.0, 8.0, 1), vec![2.0]);
        assert_eq!(log_freq_points(2.0, 8.0, 1), vec![2.0]);
        assert_eq!(octave_freq_points(2.0, 8.0, 1), vec![2.0]);
    }
}
