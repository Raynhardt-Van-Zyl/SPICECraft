use crate::analysis::{ACResult, DCAnalysis};
use crate::circuit::{Circuit, ElementType};
use crate::solver::mna::require_no_live_references;
use crate::solver::MNAMatrixComplex;
use crate::{Result, SpicError};
use std::f64::consts::TAU;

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

    pub(super) fn frequencies(&self) -> Result<Vec<f64>> {
        const MAX_POINTS: usize = 1_000_000;
        if !(1..=MAX_POINTS).contains(&self.num_points) {
            return Err(SpicError::Analysis(format!(
                "AC sweep requires 1 to {MAX_POINTS} points"
            )));
        }
        if !self.start_freq.is_finite()
            || !self.end_freq.is_finite()
            || self.start_freq < 0.0
            || self.end_freq < self.start_freq
            || (self.num_points > 1 && self.start_freq == self.end_freq)
        {
            return Err(SpicError::Analysis(
                "AC sweep requires finite, non-negative, increasing frequency bounds".into(),
            ));
        }
        if self.sweep_mode != ACSweepMode::Linear && self.start_freq == 0.0 {
            return Err(SpicError::Analysis(
                "logarithmic AC sweeps require positive frequencies".into(),
            ));
        }

        let generate = match self.sweep_mode {
            ACSweepMode::Linear => linear_freq_points,
            ACSweepMode::Decade => log_freq_points,
            ACSweepMode::Octave => octave_freq_points,
        };
        let mut frequencies = generate(self.start_freq, self.end_freq, self.num_points);
        // Avoid endpoint roundoff from exponentiation and repeated steps.
        frequencies[0] = self.start_freq;
        if self.num_points > 1 {
            frequencies[self.num_points - 1] = self.end_freq;
        }
        if frequencies.iter().any(|f| !(TAU * f).is_finite())
            || frequencies
                .windows(2)
                .any(|pair| TAU * pair[1] <= TAU * pair[0])
        {
            return Err(SpicError::Analysis(
                "AC sweep cannot represent distinct finite angular frequencies".into(),
            ));
        }
        Ok(frequencies)
    }

    /// Returns one result per requested frequency or an error for the entire sweep.
    pub fn run(&self, circuit: &Circuit) -> Result<Vec<ACResult>> {
        require_no_live_references(circuit, "AC")?;
        let frequencies = self.frequencies()?;

        let bias = ac_bias(circuit)?;
        let mut results = Vec::with_capacity(self.num_points);
        for frequency in frequencies {
            let omega = TAU * frequency;
            let mut mna = if let Some(state) = &bias {
                MNAMatrixComplex::stamp_ac_operating_point(circuit, omega, state)
            } else {
                MNAMatrixComplex::stamp_ac(circuit, omega)
            };
            let solution = mna.solve_ac().map_err(|error| {
                SpicError::Solver(format!("AC solve failed at {frequency} Hz: {error}"))
            })?;
            results.push(ACResult {
                frequency,
                omega,
                voltages: mna.node_solution(&solution),
                branch_currents: mna.branch_current_solution(&solution),
            });
        }
        Ok(results)
    }
}

pub(super) fn ac_bias(circuit: &Circuit) -> Result<Option<crate::circuit::ElementState>> {
    // A linear circuit may have a singular DC system but well-defined AC
    // behavior (e.g. a voltage source in parallel with an ideal inductor).
    let needs_bias = circuit.elements().iter().any(|element| {
        matches!(
            element.element_type(),
            ElementType::Diode
                | ElementType::Mosfet
                | ElementType::VDMOS
                | ElementType::BJT
                | ElementType::JFET
                | ElementType::BSIM3
                | ElementType::VoltageControlledSwitch
                | ElementType::CurrentControlledSwitch
        )
    });
    Ok(if needs_bias {
        Some(DCAnalysis::new().operating_point_state(circuit)?.1)
    } else {
        None
    })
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
