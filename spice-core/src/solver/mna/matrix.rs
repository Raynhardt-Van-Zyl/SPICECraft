use super::{
    behavioral::{first_live_source_name, prepare_dc_stamps, unsupported_live_references},
    SolverConfig,
};
use crate::circuit::elements::{Inductor, VoltageSource};
use crate::circuit::{Circuit, ElementState};
use crate::solver::SparseSolver;
use crate::stamping::{ComplexEquationSystem, EquationSystem};
use crate::Result;
use nalgebra::DVector;
use num_complex::Complex64;
use std::collections::HashMap;

#[derive(Clone)]
pub struct MNAMatrix {
    pub eq: EquationSystem,
    pub rhs_history: Vec<DVector<f64>>,
    pub config: SolverConfig,
    sparse_solver: Option<SparseSolver>,
    stamp_error: Option<String>,
    verify_dc_residual: bool,
}

impl MNAMatrix {
    pub fn new(num_nodes: usize) -> Self {
        Self {
            eq: EquationSystem::new(num_nodes),
            rhs_history: Vec::new(),
            config: SolverConfig::default(),
            sparse_solver: None,
            stamp_error: None,
            verify_dc_residual: false,
        }
    }

    pub fn with_config(num_nodes: usize, config: SolverConfig) -> Self {
        Self {
            eq: EquationSystem::new(num_nodes),
            rhs_history: Vec::new(),
            config: config.clone(),
            sparse_solver: if config.should_use_sparse(num_nodes) {
                Some(SparseSolver::new(num_nodes))
            } else {
                None
            },
            stamp_error: None,
            verify_dc_residual: false,
        }
    }

    pub fn new_for_circuit(circuit: &Circuit) -> Self {
        let num_nodes = circuit.node_count();
        let matrix_size = num_nodes.saturating_sub(1);
        let mut matrix = Self::new(matrix_size);
        matrix.register_branch_devices(circuit);
        matrix
    }

    fn register_branch_devices(&mut self, circuit: &Circuit) {
        for elem in circuit.elements() {
            if let Some(source) = elem.as_any().downcast_ref::<VoltageSource>() {
                self.eq.register_branch_current(&source.name);
            } else if let Some(inductor) = elem.as_any().downcast_ref::<Inductor>() {
                self.eq.register_branch_current(&inductor.name);
            }
        }
    }

    pub fn node_solution(&self, solution: &DVector<f64>) -> DVector<f64> {
        self.eq.node_solution(solution)
    }

    pub fn branch_current_solution(&self, solution: &DVector<f64>) -> HashMap<String, f64> {
        self.eq.branch_current_solution(solution)
    }

    pub fn stamp_dc(circuit: &Circuit) -> Self {
        Self::stamp_real(circuit, None)
    }

    pub fn stamp_operating_point(circuit: &Circuit, state: &ElementState) -> Self {
        Self::stamp_real(circuit, Some(state))
    }

    fn stamp_real(circuit: &Circuit, state: Option<&ElementState>) -> Self {
        let mut matrix = Self::new_for_circuit(circuit);
        let behavioral = match prepare_dc_stamps(circuit, &mut matrix.eq) {
            Ok(stamps) => stamps,
            Err(message) => {
                matrix.stamp_error = Some(message);
                return matrix;
            }
        };

        for (element_id, elem) in circuit.elements().iter().enumerate() {
            if let Some(stamp) = behavioral.get(&element_id) {
                stamp.stamp(&mut matrix.eq);
            } else if let Some(state) = state {
                elem.stamp_operating_point(&mut matrix.eq, state, element_id);
            } else {
                elem.stamp_dc(&mut matrix.eq);
            }
        }
        matrix.eq.add_gmin_shunts();
        matrix.verify_dc_residual = !behavioral.is_empty();
        if matrix.verify_dc_residual
            && (!matrix.eq.rhs.iter().all(|value| value.is_finite())
                || !matrix
                    .eq
                    .matrix_entries
                    .values()
                    .all(|value| value.is_finite()))
        {
            matrix.stamp_error = Some("behavioral DC matrix contains non-finite values".into());
        }

        matrix
    }

    pub(crate) fn validate_dc_references(circuit: &Circuit) -> Result<()> {
        if first_live_source_name(circuit).is_some() {
            let mut matrix = Self::new_for_circuit(circuit);
            prepare_dc_stamps(circuit, &mut matrix.eq).map_err(crate::SpicError::Analysis)?;
        }
        Ok(())
    }

    pub fn solve_dc(&mut self) -> Result<DVector<f64>> {
        if let Some(message) = &self.stamp_error {
            return Err(crate::SpicError::Analysis(message.clone()));
        }
        let n = self.eq.num_nodes;

        if n == 0 {
            return Ok(DVector::zeros(0));
        }

        if self.config.should_use_sparse(n) {
            return self.solve_dc_sparse();
        }

        let solution = self
            .eq
            .dense_matrix()
            .lu()
            .solve(&self.eq.rhs)
            .ok_or(crate::SpicError::SingularMatrix)?;

        self.checked_solution(solution)
    }

    pub(crate) fn solve_dc_trial(&mut self) -> Result<DVector<f64>> {
        let solution = self.solve_dc()?;
        if !self.verify_dc_residual {
            verify_dc_residual(&self.eq, &solution)?;
        }
        Ok(solution)
    }

    pub fn solve_dc_sparse(&mut self) -> Result<DVector<f64>> {
        if let Some(message) = &self.stamp_error {
            return Err(crate::SpicError::Analysis(message.clone()));
        }
        let n = self.eq.num_nodes;

        if n == 0 {
            return Ok(DVector::zeros(0));
        }

        if self.sparse_solver.is_none() {
            self.sparse_solver = Some(SparseSolver::new(n));
        }

        if let Some(solver) = &mut self.sparse_solver {
            let solution = solver.solve_real_entries(n, self.eq.sparse_entries(), &self.eq.rhs)?;
            self.checked_solution(solution)
        } else {
            Err(crate::SpicError::SingularMatrix)
        }
    }

    fn checked_solution(&self, solution: DVector<f64>) -> Result<DVector<f64>> {
        if !solution.iter().all(|value| value.is_finite()) {
            return Err(crate::SpicError::Solver(
                "DC solve produced a non-finite solution".into(),
            ));
        }
        if self.verify_dc_residual {
            verify_dc_residual(&self.eq, &solution)?;
        }
        Ok(solution)
    }

    pub fn invalidate_sparse(&mut self) {
        if let Some(solver) = &mut self.sparse_solver {
            solver.invalidate();
        }
    }

    pub fn save_state(&mut self) {
        self.rhs_history.push(self.eq.rhs.clone());
    }
}

fn verify_dc_residual(equations: &EquationSystem, solution: &DVector<f64>) -> Result<()> {
    const RELATIVE_TOLERANCE: f64 = 1e-8;

    let mut scale: Vec<_> = equations.rhs.iter().map(|rhs| rhs.abs()).collect();
    for (row, column, coefficient) in equations.sparse_entries() {
        let value = solution[column];
        let term = coefficient * value;
        if !term.is_finite() || (coefficient != 0.0 && value != 0.0 && !term.is_normal()) {
            return Err(crate::SpicError::Solver(format!(
                "DC solution residual cannot be verified in equation {} because a matrix product is outside the normal floating-point range",
                row + 1
            )));
        }
        scale[row] = scale[row].max(term.abs());
    }

    // Check |b - Ax| relative to |b| + sum(|A_ij x_j|) per row. Scaling before
    // summation keeps both quantities bounded even when the unscaled sums overflow.
    let mut residual: Vec<_> = equations
        .rhs
        .iter()
        .zip(&scale)
        .map(|(&rhs, &scale)| if scale == 0.0 { 0.0 } else { rhs / scale })
        .collect();
    let mut magnitude: Vec<_> = residual.iter().map(|value| value.abs()).collect();
    for (row, column, coefficient) in equations.sparse_entries() {
        if scale[row] != 0.0 {
            let scaled_term = (coefficient * solution[column]) / scale[row];
            residual[row] -= scaled_term;
            magnitude[row] += scaled_term.abs();
        }
    }

    if let Some(row) = residual
        .iter()
        .zip(magnitude)
        .position(|(&error, total)| !error.is_finite() || error.abs() > RELATIVE_TOLERANCE * total)
    {
        return Err(crate::SpicError::Solver(format!(
            "DC solution residual is too large in equation {}",
            row + 1
        )));
    }
    Ok(())
}

pub struct MNAMatrixComplex {
    pub eq: ComplexEquationSystem,
    pub config: SolverConfig,
    sparse_solver: Option<SparseSolver>,
    stamp_error: Option<String>,
}

impl MNAMatrixComplex {
    pub fn new(num_nodes: usize) -> Self {
        Self {
            eq: ComplexEquationSystem::new(num_nodes),
            config: SolverConfig::default(),
            sparse_solver: None,
            stamp_error: None,
        }
    }

    pub fn with_config(num_nodes: usize, config: SolverConfig) -> Self {
        Self {
            eq: ComplexEquationSystem::new(num_nodes),
            config: config.clone(),
            sparse_solver: if config.should_use_sparse(num_nodes) {
                Some(SparseSolver::new(num_nodes))
            } else {
                None
            },
            stamp_error: None,
        }
    }

    pub fn node_solution(&self, solution: &DVector<Complex64>) -> DVector<Complex64> {
        self.eq.node_solution(solution)
    }

    pub fn branch_current_solution(
        &self,
        solution: &DVector<Complex64>,
    ) -> HashMap<String, Complex64> {
        self.eq.branch_current_solution(solution)
    }

    pub fn stamp_ac(circuit: &Circuit, omega: f64) -> Self {
        Self::stamp_complex(circuit, omega, None)
    }

    fn register_branch_devices(&mut self, circuit: &Circuit) {
        for elem in circuit.elements() {
            if let Some(source) = elem.as_any().downcast_ref::<VoltageSource>() {
                self.eq.register_branch_current(&source.name);
            } else if let Some(inductor) = elem.as_any().downcast_ref::<Inductor>() {
                self.eq.register_branch_current(&inductor.name);
            }
        }
    }

    pub fn stamp_ac_operating_point(circuit: &Circuit, omega: f64, state: &ElementState) -> Self {
        Self::stamp_complex(circuit, omega, Some(state))
    }

    fn stamp_complex(circuit: &Circuit, omega: f64, state: Option<&ElementState>) -> Self {
        let num_nodes = circuit.node_count();
        let matrix_size = num_nodes.saturating_sub(1);
        let mut matrix = Self::new(matrix_size);
        if let Some(message) = unsupported_live_references(circuit, "AC") {
            matrix.stamp_error = Some(message);
            return matrix;
        }
        matrix.register_branch_devices(circuit);

        for (element_id, elem) in circuit.elements().iter().enumerate() {
            if let Some(state) = state {
                elem.stamp_ac_operating_point(&mut matrix.eq, omega, state, element_id);
            } else {
                elem.stamp_ac(&mut matrix.eq, omega);
            }
        }
        matrix.eq.add_gmin_shunts();

        matrix
    }

    pub fn solve_ac(&mut self) -> Result<DVector<Complex64>> {
        if let Some(message) = &self.stamp_error {
            return Err(crate::SpicError::Analysis(message.clone()));
        }
        let n = self.eq.num_nodes;

        if n == 0 {
            return Ok(DVector::zeros(0));
        }

        if self.config.should_use_sparse(n) {
            return self.solve_ac_sparse();
        }

        let solution = self
            .eq
            .dense_matrix()
            .lu()
            .solve(&self.eq.rhs)
            .ok_or(crate::SpicError::SingularMatrix)?;

        Ok(solution)
    }

    pub fn solve_ac_sparse(&mut self) -> Result<DVector<Complex64>> {
        if let Some(message) = &self.stamp_error {
            return Err(crate::SpicError::Analysis(message.clone()));
        }
        let n = self.eq.num_nodes;

        if n == 0 {
            return Ok(DVector::zeros(0));
        }

        if self.sparse_solver.is_none() {
            self.sparse_solver = Some(SparseSolver::new(n));
        }

        if let Some(solver) = &mut self.sparse_solver {
            solver.solve_complex_entries(n, self.eq.sparse_entries(), &self.eq.rhs)
        } else {
            Err(crate::SpicError::SingularMatrix)
        }
    }

    pub fn invalidate_sparse(&mut self) {
        if let Some(solver) = &mut self.sparse_solver {
            solver.invalidate();
        }
    }
}

#[cfg(test)]
mod residual_tests {
    use super::*;

    #[test]
    fn residual_sums_wide_cancellations_without_overflow() {
        let mut equations = EquationSystem::new(3);
        equations.add_matrix(0, 0, 1e308);
        equations.add_matrix(0, 1, 1e308);
        equations.add_matrix(0, 2, -1e308);
        equations.add_rhs(0, 1e308);

        assert!(verify_dc_residual(&equations, &DVector::from_element(3, 1.0)).is_ok());
        let error = verify_dc_residual(&equations, &DVector::from_vec(vec![2.0, 1.0, 2.0]))
            .unwrap_err()
            .to_string();
        assert!(error.contains("residual cannot be verified"), "{error}");
    }
}
