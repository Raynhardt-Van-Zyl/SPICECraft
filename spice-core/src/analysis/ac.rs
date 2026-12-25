use crate::analysis::{ACResult, DCAnalysis, SweepExecutor};
use crate::circuit::{elements::uses_nonlinear_bias, Circuit, ElementType};
use crate::solver::{mna::AcPlan, MNAMatrixComplex, SparseSolver};
use crate::{Result, SpicError};
use std::{f64::consts::TAU, ops::ControlFlow};

const MAX_POINTS: usize = 1_000_000;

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

// Only the collecting path may move delivery into the private pool.
// Streaming callbacks can hold caller-local state.
enum AcOutput<'a> {
    Collect(&'a mut Vec<ACResult>),
    Visit(&'a mut dyn FnMut(ACResult) -> Result<ControlFlow<()>>),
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

    fn validate_bounds(&self) -> Result<()> {
        if !(1..=MAX_POINTS).contains(&self.num_points) {
            return Err(SpicError::Analysis(format!(
                "AC sweep requires 1 to {MAX_POINTS} points"
            )));
        }
        if !self.start_freq.is_finite()
            || !self.end_freq.is_finite()
            || self.start_freq < 0.0
            || self.end_freq < self.start_freq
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

        Ok(())
    }

    pub(crate) fn frequencies(&self) -> Result<Vec<f64>> {
        self.validate_bounds()?;
        if self.num_points > 1 && self.start_freq == self.end_freq {
            return Err(SpicError::Analysis(
                "multiple AC points require distinct frequency bounds".into(),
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
        Self::check_grid(frequencies)
    }

    fn check_grid(frequencies: Vec<f64>) -> Result<Vec<f64>> {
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

    // Standard DEC/OCT cards specify how many steps fit in a factor of 10/2.
    // Generate each interval from its own anchor, without stretching a partial
    // interval to hit an off-grid stop or accumulating roundoff across steps.
    pub(crate) fn interval_frequencies(&self) -> Result<Vec<f64>> {
        self.validate_bounds()?;
        let base: f64 = match self.sweep_mode {
            ACSweepMode::Decade => 10.0,
            ACSweepMode::Octave => 2.0,
            ACSweepMode::Linear => {
                return Err(SpicError::Analysis(
                    "AC interval density requires a decade or octave sweep".into(),
                ))
            }
        };
        let too_many = || SpicError::Analysis(format!("AC sweep exceeds {MAX_POINTS} points"));
        let density = self.num_points as f64;
        // Logs are only a capacity estimate. Near the limit, count actual
        // samples to avoid accepting or rejecting a grid on a rounded log.
        let estimate = (self.end_freq.log2() - self.start_freq.log2()) / base.log2() * density;
        if estimate > MAX_POINTS as f64 + 1.0 {
            return Err(too_many());
        }
        let mut points = Vec::with_capacity((estimate as usize + 2).min(MAX_POINTS));
        let mut anchor = self.start_freq;
        let mut interval = 0;
        while anchor <= self.end_freq {
            for index in 0..self.num_points {
                let frequency = anchor * base.powf(index as f64 / density);
                if frequency > self.end_freq {
                    return Self::check_grid(points);
                }
                if points.len() == MAX_POINTS {
                    return Err(too_many());
                }
                points.push(frequency);
                if frequency == self.end_freq {
                    return Self::check_grid(points);
                }
            }
            interval += 1;
            anchor = if self.sweep_mode == ACSweepMode::Octave {
                // Binary scaling is exact until overflow.
                anchor * 2.0
            } else {
                // Scaling the decimal spelling keeps 0.07 -> 0.7 on-grid
                // and avoids overflowing 10^interval on very wide sweeps.
                format!("{}e{interval}", self.start_freq)
                    .parse::<f64>()
                    .map_err(|_| SpicError::Analysis("invalid AC decade boundary".into()))?
            };
        }
        Self::check_grid(points)
    }

    /// Returns one result per requested frequency or an error for the entire sweep.
    pub fn run(&self, circuit: &Circuit) -> Result<Vec<ACResult>> {
        self.run_with_executor(circuit, &SweepExecutor::default())
    }

    /// Solve the frequency sweep with the supplied executor.
    ///
    /// Bias and device stamps run on the calling thread in frequency order.
    /// Workers solve independent matrices. A batch may stamp frequencies
    /// beyond the first failure, but only the earliest error is returned.
    pub fn run_with_executor(
        &self,
        circuit: &Circuit,
        executor: &SweepExecutor,
    ) -> Result<Vec<ACResult>> {
        Self::solve_frequencies(circuit, self.frequencies()?, executor)
    }

    pub(crate) fn run_per_interval_with_executor(
        &self,
        circuit: &Circuit,
        executor: &SweepExecutor,
    ) -> Result<Vec<ACResult>> {
        Self::solve_frequencies(circuit, self.interval_frequencies()?, executor)
    }

    fn solve_frequencies(
        circuit: &Circuit,
        frequencies: Vec<f64>,
        executor: &SweepExecutor,
    ) -> Result<Vec<ACResult>> {
        let mut results = Vec::with_capacity(frequencies.len());
        let _ = Self::execute_frequencies(
            circuit,
            frequencies,
            executor,
            AcOutput::Collect(&mut results),
        )?;
        Ok(results)
    }

    pub(crate) fn visit_frequencies(
        circuit: &Circuit,
        frequencies: Vec<f64>,
        executor: &SweepExecutor,
        mut visit: impl FnMut(ACResult) -> Result<ControlFlow<()>>,
    ) -> Result<ControlFlow<()>> {
        Self::execute_frequencies(circuit, frequencies, executor, AcOutput::Visit(&mut visit))
    }

    fn execute_frequencies(
        circuit: &Circuit,
        frequencies: Vec<f64>,
        executor: &SweepExecutor,
        mut output: AcOutput<'_>,
    ) -> Result<ControlFlow<()>> {
        let bias = ac_bias(circuit)?;
        let context = |frequency, error| match error {
            SpicError::Analysis(reason) => {
                SpicError::Analysis(format!("AC at {frequency} Hz: {reason}"))
            }
            other => SpicError::Solver(format!("AC solve failed at {frequency} Hz: {other}")),
        };
        if frequencies.len() > 1 {
            if let Some(plan) = AcPlan::compile_with_bias(circuit, bias.as_ref()) {
                // The plan owns no device trait objects. Share only its
                // immutable columns, branch layout and symbolic analysis.
                let solve = |workspace: &mut SparseSolver, frequency| {
                    let omega = TAU * frequency;
                    let solution = plan
                        .solve(omega, workspace)
                        .map_err(|error| context(frequency, error))?;
                    Ok(ACResult {
                        frequency,
                        omega,
                        voltages: plan.equations.node_solution(&solution),
                        branch_currents: plan.equations.branch_current_solution(&solution),
                    })
                };
                return match output {
                    AcOutput::Collect(rows) => {
                        executor.collect_batches(&frequencies, rows, solve)?;
                        Ok(ControlFlow::Continue(()))
                    }
                    AcOutput::Visit(visit) => {
                        executor.visit_with_state(frequencies.into_iter(), visit, solve)
                    }
                };
            }
        }
        // Keep custom stamping on the caller and bound live matrices to one batch.
        let systems = frequencies.into_iter().map(|frequency| {
            let omega = TAU * frequency;
            let mna = if let Some(state) = &bias {
                MNAMatrixComplex::stamp_ac_operating_point(circuit, omega, state)
            } else {
                MNAMatrixComplex::stamp_ac(circuit, omega)
            };
            (frequency, omega, mna)
        });
        executor.visit_with_state(
            systems,
            |row| match &mut output {
                AcOutput::Visit(visit) => visit(row),
                AcOutput::Collect(rows) => {
                    rows.push(row);
                    Ok(ControlFlow::Continue(()))
                }
            },
            |workspace: &mut SparseSolver, (frequency, omega, mut mna)| {
                let solution = mna
                    .solve_ac_with_workspace(workspace)
                    .map_err(|error| context(frequency, error))?;
                Ok(ACResult {
                    frequency,
                    omega,
                    voltages: mna.node_solution(&solution),
                    branch_currents: mna.branch_current_solution(&solution),
                })
            },
        )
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
        ) || uses_nonlinear_bias(element.as_ref())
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
mod couplings;
#[cfg(test)]
mod inductors;
#[cfg(test)]
mod profile;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        circuit::elements::{Capacitor, Resistor, VoltageSource},
        solver::sparse_solver::take_factorization_counts,
    };
    use num_complex::Complex64;

    // In this bank all output nodes become independent once Vin is known.
    const SCALAR: bool = cfg!(feature = "experimental-ac-scalar");

    fn high_pass_bank(unknowns: usize) -> Circuit {
        let mut circuit = Circuit::new("Parallel high-pass filters");
        let input = circuit.get_or_create_node("in");
        circuit.add_element(Box::new(VoltageSource::ac("V1", input, 0, 1., 0.)));
        // The input voltage and V1 current account for two unknowns.
        for i in 0..unknowns - 2 {
            let output = circuit.get_or_create_node(&format!("out{i}"));
            circuit.add_element(Box::new(Capacitor::new(
                format!("C{i}"),
                input,
                output,
                1e-7,
            )));
            circuit.add_element(Box::new(Resistor::new(format!("R{i}"), output, 0, 1e3)));
        }
        // A zero bridge must not force rebuilding the sparse input at
        // every frequency just to discard two permanently inactive slots.
        let a = circuit.get_node_index("out0").unwrap();
        let b = circuit.get_node_index("out1").unwrap();
        circuit.add_element(Box::new(Capacitor::new("Czero", a, b, 0.)));
        circuit
    }

    #[test]
    fn ac_sweep_reuses_only_symbolic_analysis_and_matches_cold_solves() {
        for unknowns in [99, 100, 101] {
            let circuit = high_pass_bank(unknowns);
            let sparse = unknowns >= 100;
            // Numeric LU at DC needs its own active pattern. The scalar
            // schedule instead skips the inactive capacitive couplings.
            assert_eq!(AcPlan::compile(&circuit).is_some(), sparse);
            for (start, patterns) in [(0., 2), (1., 1), (1., 1)] {
                take_factorization_counts();
                let results = ACAnalysis::new(start, 2_000., 5)
                    .with_sweep_mode(ACSweepMode::Linear)
                    .run(&circuit)
                    .unwrap();
                assert_eq!(results.len(), 5);
                assert_eq!(
                    take_factorization_counts(),
                    if !sparse {
                        (0, 0)
                    } else if SCALAR {
                        (1, 0)
                    } else {
                        (patterns, 5)
                    }
                );
                for result in results {
                    let mut cold = MNAMatrixComplex::stamp_ac(&circuit, result.omega);
                    assert_eq!(cold.eq.num_nodes, unknowns);
                    let solved = cold.solve_ac().unwrap();
                    if sparse && SCALAR {
                        assert_eq!(result.voltages.len(), unknowns - 1);
                        assert_eq!(result.branch_currents.len(), 1);
                        for (v, reference) in result.voltages.iter().zip(solved.iter()) {
                            assert!((v - reference).norm() < 1e-14);
                        }
                        let current = cold.branch_current_solution(&solved)["v1"];
                        assert!((result.branch_currents["v1"] - current).norm() < 1e-14);
                    } else {
                        assert_eq!(result.voltages, cold.node_solution(&solved));
                        assert_eq!(
                            result.branch_currents,
                            cold.branch_current_solution(&solved)
                        );
                    }

                    // Each capacitor drives a 1 kΩ load and the 1 pS node shunt.
                    let g = 1e-3 + 1e-12;
                    let yc = Complex64::new(0., result.omega * 1e-7);
                    let output = yc / (g + yc);
                    let current = -(unknowns as f64 - 2.) * g * output - 1e-12;
                    assert!((result.voltages[1] - output).norm() < 1e-12);
                    assert!((result.branch_currents["v1"] - current).norm() < 1e-12);
                }
                assert_eq!(
                    take_factorization_counts(),
                    if sparse { (5, 5) } else { (0, 0) }
                );
            }
        }
    }

    #[test]
    fn sparse_parallel_sweep_analyzes_each_active_slot_once_per_pattern() {
        let mut circuit = high_pass_bank(101);
        // An unnamed resistive sense model requires ordinary stamping.
        circuit.add_element(Box::new(crate::circuit::elements::CCCS::new(
            "F", 1, 0, 1, 0.,
        )));
        assert!(AcPlan::compile(&circuit).is_none());
        let executor = SweepExecutor::new(3).unwrap();
        // Two full batches and a partial batch. A new sweep starts cold,
        // even on the same pool. A DC point changes only the first slot.
        for (start, points, patterns) in [(1., 8, 3), (1., 8, 3), (0., 8, 4), (1., 2, 2)] {
            let sweep = ACAnalysis::new(start, 2_000., points).with_sweep_mode(ACSweepMode::Linear);
            let expected = sweep.run(&circuit).unwrap();
            let actual = sweep.run_with_executor(&circuit, &executor).unwrap();
            assert_eq!(executor.take_factorization_counts(), (patterns, points));
            assert_eq!(actual.len(), expected.len());
            for (sample, reference) in actual.iter().zip(expected) {
                assert_eq!(sample.frequency, reference.frequency);
                assert_eq!(sample.voltages, reference.voltages);
                assert_eq!(sample.branch_currents, reference.branch_currents);
            }
        }
    }

    #[test]
    fn compiled_parallel_sweep_shares_one_layout_and_retains_grid_order() {
        let circuit = high_pass_bank(101);
        let executor = SweepExecutor::new(3).unwrap();
        for (start, points, fallback) in [(1., 8, 0), (0., 8, 1), (1., 2, 0)] {
            let sweep = ACAnalysis::new(start, 2_000., points).with_sweep_mode(ACSweepMode::Linear);
            let expected = sweep.run(&circuit).unwrap();
            take_factorization_counts();
            let results = sweep.run_with_executor(&circuit, &executor).unwrap();
            assert_eq!(take_factorization_counts(), (1, 0));
            assert_eq!(
                executor.take_factorization_counts(),
                if SCALAR { (0, 0) } else { (fallback, points) }
            );
            assert_eq!(results.len(), expected.len());
            for (actual, reference) in results.iter().zip(expected) {
                assert_eq!(actual.frequency, reference.frequency);
                assert_eq!(actual.voltages, reference.voltages);
                assert_eq!(actual.branch_currents, reference.branch_currents);
            }
        }
    }

    #[test]
    fn sparse_sweep_validates_each_stamp_before_reusing_the_pattern() {
        let mut circuit = high_pass_bank(100);
        let node = circuit.get_or_create_node("overflow");
        circuit.add_element(Box::new(Capacitor::new("Cbig", node, 0, 1e306)));
        // The first two points are finite. Both subsequent stamps overflow.
        for workers in [1, 2] {
            let executor = SweepExecutor::new(workers).unwrap();
            take_factorization_counts();
            executor.take_factorization_counts();
            let error = ACAnalysis::new(1., 1_000., 4)
                .run_with_executor(&circuit, &executor)
                .unwrap_err()
                .to_string();
            assert!(
                error.contains("100 Hz") && error.contains("non-finite"),
                "{error}"
            );
            assert_eq!(
                take_factorization_counts(),
                (1, if workers == 1 && !SCALAR { 2 } else { 0 })
            );
            if workers > 1 {
                assert_eq!(
                    executor.take_factorization_counts(),
                    (0, if SCALAR { 0 } else { 2 })
                );
            }
        }
    }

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
