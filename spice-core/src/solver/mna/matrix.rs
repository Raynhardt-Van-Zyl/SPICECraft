use super::{
    behavioral::{first_live_source_name, prepare_ac_stamps, prepare_real_stamps},
    real_equilibration::{equilibrate, validate_system},
    real_residual, SolverConfig,
};
use crate::circuit::elements::{
    uses_nonlinear_bias, Diode, Inductor, Resistor, VoltageSource, CCCS, CCVS, VCVS,
};
use crate::circuit::{Circuit, ElementState};
use crate::solver::{sparse_solver::SparseFactor, SparseSolver};
use crate::stamping::{ComplexEquationSystem, EquationSystem};
use crate::{Result, SpicError};
use nalgebra::{DVector, Dyn, LU};
use num_complex::Complex64;
use std::collections::HashMap;

#[cfg(test)]
mod fixed_dc_tests;

// Allocate every named branch before resolving controls, independent of the
// netlist order. Unnamed CCVS sensing uses the resistive companion instead.
fn prepare_devices(circuit: &Circuit, mut register: impl FnMut(&str) -> usize) -> Option<String> {
    let private = circuit.intrinsic_nodes().private_count();
    let mut next = circuit.node_count().saturating_sub(1) + private;
    for element in circuit.elements() {
        let device = element.as_any();
        // Nominal values and temperatures can both vary in a nested sweep.
        // Check the combination before a negative or infinite resistance
        // can produce a plausible finite stamp, even on grounded devices.
        if let Some(resistor) = device.downcast_ref::<Resistor>() {
            if let Some(message) = resistor.validate_resistance() {
                return Some(message);
            }
            continue;
        }
        // Rust callers can change the public model fields after assembly.
        // A malformed knee must never silently turn off reverse breakdown.
        if let Some(d) = device.downcast_ref::<Diode>() {
            if d.bv.is_some() && !d.valid_temperature_model() {
                return Some(format!(
                    "invalid breakdown parameters for diode '{}' (BV, IBV, NBV)",
                    d.name
                ));
            }
            continue;
        }
        if device.is::<VoltageSource>()
            || device.is::<Inductor>()
            || device.is::<VCVS>()
            || device
                .downcast_ref::<CCVS>()
                .is_some_and(|h| h.sense_source_name.is_some())
        {
            let name = element.get_name();
            // A new branch extends the voltage block by one unknown. The
            // registry returns an earlier index for a case-insensitive alias.
            if register(name) != next {
                return Some(format!(
                    "ambiguous branch current for duplicate device '{name}'"
                ));
            }
            next += 1;
        }
    }
    None
}

// Behavioral voltage branches are registered after ordinary branches.
// Check the complete table so a missing named control never falls back to
// the unrelated programmatic resistance model.
fn missing_control(circuit: &Circuit, branch: impl Fn(&str) -> Option<usize>) -> Option<String> {
    for element in circuit.elements() {
        let device = element.as_any();
        let control = if let Some(f) = device.downcast_ref::<CCCS>() {
            f.sense_source_name.as_deref()
        } else if let Some(h) = device.downcast_ref::<CCVS>() {
            h.sense_source_name.as_deref()
        } else {
            None
        };
        if let Some(name) = control {
            if branch(name).is_none() {
                return Some(format!(
                    "controlled source '{}' references unknown branch '{name}'",
                    element.get_name()
                ));
            }
        }
    }
    None
}

#[derive(Clone)]
pub struct MNAMatrix {
    pub eq: EquationSystem,
    pub rhs_history: Vec<DVector<f64>>,
    pub config: SolverConfig,
    sparse_solver: Option<SparseSolver>,
    stamp_error: Option<String>,
}

type SparseSolve = Box<SparseFactor<f64>>;

/// One integration run owns at most one previous sparse factorization.
#[derive(Default)]
pub(crate) struct TransientWorkspace {
    symbolic: SparseSolver,
    previous: Option<StampedFactor>,
}

struct StampedFactor {
    size: usize,
    entries: HashMap<(usize, usize), f64>,
    solve: SparseSolve,
}

impl StampedFactor {
    fn matches(&self, system: &EquationSystem) -> bool {
        self.size == system.num_nodes
            && self.entries.len() == system.matrix_entries.len()
            && self.entries.iter().all(|(key, value)| {
                system
                    .matrix_entries
                    .get(key)
                    .is_some_and(|v| v.to_bits() == value.to_bits())
            })
    }
}

impl TransientWorkspace {
    /// Every device has already stamped this trial. Even equal requested
    /// timesteps can produce different actual intervals and coefficients.
    pub(crate) fn solve(
        &mut self,
        mut matrix: MNAMatrix,
    ) -> Result<(DVector<f64>, HashMap<String, f64>)> {
        let sparse = matrix.config.should_use_sparse(matrix.eq.num_nodes);
        // Drop the old factor before a replacement can be allocated.
        let mut factor = self
            .previous
            .take()
            .filter(|old| sparse && old.matches(&matrix.eq))
            .map(|old| RealFactor::Sparse(old.solve));
        let solution = matrix.solve_real(sparse, &mut factor, Some(&mut self.symbolic))?;
        let nodes = matrix.node_solution(&solution);
        let currents = matrix.branch_current_solution(&solution);
        // Only a verified, unscaled LU is reusable. The scaled retry depends
        // on the RHS and clears the factor before it runs. Take ownership of
        // the finished stamp without copying its coefficient table.
        if let Some(RealFactor::Sparse(solve)) = factor {
            self.previous = Some(StampedFactor {
                size: matrix.eq.num_nodes,
                entries: matrix.eq.matrix_entries,
                solve,
            });
        }
        Ok((nodes, currents))
    }

    #[cfg(test)]
    pub(crate) fn forget_numeric(&mut self) {
        self.previous = None;
    }
}

enum RealFactor {
    Dense(LU<f64, Dyn, Dyn>),
    Sparse(SparseSolve),
}

impl RealFactor {
    fn new(equations: &EquationSystem, sparse: Option<&mut SparseSolver>) -> Result<Self> {
        #[cfg(test)]
        fixed_dc_tests::count_factorization();
        if let Some(solver) = sparse {
            let solve =
                solver.factor_real_entries(equations.num_nodes, equations.sparse_entries())?;
            Ok(Self::Sparse(Box::new(solve)))
        } else {
            Ok(Self::Dense(equations.dense_matrix().lu()))
        }
    }

    fn solve(&self, rhs: &DVector<f64>) -> Result<DVector<f64>> {
        match self {
            Self::Dense(lu) => lu.solve(rhs).ok_or(SpicError::SingularMatrix),
            Self::Sparse(solve) => Ok(solve.solve(rhs)),
        }
    }
}

/// A numeric LU can serve more than one drive only while the stamped
/// coefficients are fixed. This borrow permits changes to the RHS alone.
pub(crate) struct FixedDc<'a> {
    matrix: &'a mut MNAMatrix,
    factor: Option<RealFactor>,
}

impl FixedDc<'_> {
    pub(crate) fn matrix(&self) -> &MNAMatrix {
        self.matrix
    }

    pub(crate) fn rhs_mut(&mut self) -> &mut [f64] {
        self.matrix.eq.rhs.as_mut_slice()
    }

    pub(crate) fn solve(&mut self) -> Result<DVector<f64>> {
        let sparse = self
            .matrix
            .config
            .should_use_sparse(self.matrix.eq.num_nodes);
        self.matrix.solve_real(sparse, &mut self.factor, None)
    }

    /// Solve a bounded group of independent drives in their original order.
    /// Only a verified scalar solve can initialize the LU. This also checks
    /// the fixed matrix and the first drive before making a batch.
    /// On high-fill matrices faer can round a multi-column solve differently
    /// from separate scalar solves. Every column still needs its own check.
    #[cfg(any(test, feature = "experimental-dc-batch"))]
    pub(crate) fn solve_batch(&mut self, rhs: Vec<DVector<f64>>) -> Result<Vec<DVector<f64>>> {
        let mut solutions = Vec::with_capacity(rhs.len());
        let mut drives = rhs.into_iter();
        if self.factor.is_none() {
            if let Some(first) = drives.next() {
                self.matrix.eq.rhs = first;
                solutions.push(self.solve()?);
            }
        }
        let remaining = drives.as_slice();
        if let Some(RealFactor::Sparse(lu)) = &self.factor {
            let n = self.matrix.eq.num_nodes;
            if (2..=8).contains(&remaining.len())
                && remaining
                    .iter()
                    .all(|column| column.len() == n && column.iter().all(|x| x.is_finite()))
            {
                #[cfg(test)]
                fixed_dc_tests::count_batch();
                for mut solution in lu.solve_batch(remaining) {
                    self.matrix.eq.rhs = drives.next().expect("one RHS per solution");
                    if real_residual::verify_candidate(&self.matrix.eq, &mut solution).is_err() {
                        // Refinement and equilibration can discard the LU.
                        // Replay this and all later drives in scalar order.
                        solutions.push(self.solve()?);
                        break;
                    }
                    #[cfg(test)]
                    fixed_dc_tests::count_drive();
                    solutions.push(solution);
                }
            }
        }
        for drive in drives {
            self.matrix.eq.rhs = drive;
            solutions.push(self.solve()?);
        }
        Ok(solutions)
    }
}

impl MNAMatrix {
    pub fn new(num_nodes: usize) -> Self {
        Self {
            eq: EquationSystem::new(num_nodes),
            rhs_history: Vec::new(),
            config: SolverConfig::default(),
            sparse_solver: None,
            stamp_error: None,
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
        }
    }

    pub fn new_for_circuit(circuit: &Circuit) -> Self {
        let num_nodes = circuit.node_count();
        let matrix_size = num_nodes.saturating_sub(1);
        let mut matrix = Self::new(matrix_size);
        matrix.eq.reserve_intrinsic_nodes(circuit.intrinsic_nodes());
        matrix.stamp_error =
            prepare_devices(circuit, |name| matrix.eq.register_branch_current(name));
        matrix
    }

    pub fn node_solution(&self, solution: &DVector<f64>) -> DVector<f64> {
        self.eq.node_solution(solution)
    }

    pub fn branch_current_solution(&self, solution: &DVector<f64>) -> HashMap<String, f64> {
        self.eq.branch_current_solution(solution)
    }

    pub fn stamp_dc(circuit: &Circuit) -> Self {
        // The reserved nodes of a transistor are found by its position. An
        // empty state gives it the same default bias as stamp_dc.
        let unbiased = ElementState::new();
        Self::stamp_real(circuit, None, |id, element, eq| {
            if eq.intrinsic_nodes(id).is_some() {
                element.stamp_operating_point(eq, &unbiased, id);
            } else {
                element.stamp_dc(eq);
            }
        })
    }

    pub fn stamp_operating_point(circuit: &Circuit, state: &ElementState) -> Self {
        Self::stamp_real(circuit, None, |id, element, eq| {
            element.stamp_operating_point(eq, state, id);
        })
    }

    /// Solve behavioral references in the same system as the other devices.
    /// Only TIME and device history are known before solving the current step.
    pub(crate) fn stamp_transient(
        circuit: &Circuit,
        dt: f64,
        state: &ElementState,
        bias: &ElementState,
    ) -> Result<Self> {
        let mut trial = Ok(());
        let mut matrix = Self::stamp_real(circuit, Some(state.time), |id, elem, eq| {
            if trial.is_err() {
                return;
            }
            if uses_nonlinear_bias(elem) {
                trial = elem.stamp_transient_operating_point(eq, dt, state, bias, id);
            } else {
                elem.stamp_transient_for_element(eq, dt, state, id);
            }
        });
        trial?;
        if let Some(message) = matrix.stamp_error.take() {
            return Err(SpicError::Analysis(format!(
                "transient at t={:e} s: {message}",
                state.time
            )));
        }
        Ok(matrix)
    }

    pub(crate) fn stamp_real(
        circuit: &Circuit,
        transient_time: Option<f64>,
        mut stamp_device: impl FnMut(usize, &dyn crate::circuit::Element, &mut EquationSystem),
    ) -> Self {
        let mut matrix = Self::new_for_circuit(circuit);
        let behavioral = match prepare_real_stamps(circuit, &mut matrix.eq, transient_time) {
            Ok(stamps) => stamps,
            Err(message) => {
                matrix.stamp_error = Some(message);
                return matrix;
            }
        };

        if matrix.stamp_error.is_some() {
            return matrix;
        }
        if let Some(message) = missing_control(circuit, |name| matrix.eq.branch_current_index(name))
        {
            matrix.stamp_error = Some(message);
            return matrix;
        }

        for (element_id, elem) in circuit.elements().iter().enumerate() {
            if let Some(stamp) = behavioral.get(&element_id) {
                stamp.stamp(&mut matrix.eq);
            } else {
                stamp_device(element_id, elem.as_ref(), &mut matrix.eq);
            }
        }
        matrix.eq.add_gmin_shunts();
        if !behavioral.is_empty()
            && (!matrix.eq.rhs.iter().all(|value| value.is_finite())
                || !matrix
                    .eq
                    .matrix_entries
                    .values()
                    .all(|value| value.is_finite()))
        {
            let analysis = if transient_time.is_some() {
                "transient"
            } else {
                "DC"
            };
            matrix.stamp_error = Some(format!(
                "behavioral {analysis} matrix contains non-finite values"
            ));
        }

        matrix
    }

    pub(crate) fn validate_dc_references(circuit: &Circuit) -> Result<()> {
        if first_live_source_name(circuit).is_some() {
            let mut matrix = Self::new_for_circuit(circuit);
            prepare_real_stamps(circuit, &mut matrix.eq, None)
                .map_err(crate::SpicError::Analysis)?;
        }
        Ok(())
    }

    /// Solve and verify the real DC equations with the configured backend.
    pub fn solve_dc(&mut self) -> Result<DVector<f64>> {
        self.fixed_dc().solve()
    }

    pub(crate) fn fixed_dc(&mut self) -> FixedDc<'_> {
        FixedDc {
            matrix: self,
            factor: None,
        }
    }

    pub(crate) fn solve_dc_trial(&mut self) -> Result<DVector<f64>> {
        self.solve_dc()
    }

    /// Solve and verify the real DC equations with the sparse backend.
    pub fn solve_dc_sparse(&mut self) -> Result<DVector<f64>> {
        self.solve_real(true, &mut None, None)
    }

    fn solve_real(
        &mut self,
        sparse: bool,
        factor: &mut Option<RealFactor>,
        workspace: Option<&mut SparseSolver>,
    ) -> Result<DVector<f64>> {
        if let Some(message) = &self.stamp_error {
            return Err(crate::SpicError::Analysis(message.clone()));
        }
        let original = &self.eq;
        validate_system(original)?;
        let size = original.num_nodes;
        if size == 0 {
            return Ok(DVector::zeros(0));
        }

        #[cfg(test)]
        fixed_dc_tests::count_drive();
        let mut solver = if sparse {
            let solver = workspace.unwrap_or_else(|| {
                self.sparse_solver
                    .get_or_insert_with(|| SparseSolver::new(size))
            });
            // The public equation system can be replaced between solves.
            if solver.n() != size {
                solver.invalidate();
            }
            Some(solver)
        } else {
            None
        };
        if factor.is_none() {
            *factor = Some(RealFactor::new(original, solver.as_deref_mut())?);
        }
        solve_real_verified(original, factor, |scaled| {
            RealFactor::new(scaled, solver)?.solve(&scaled.rhs)
        })
    }

    /// How far the equations still move `solution`, without the part that
    /// rounding their terms explains.
    pub(crate) fn remaining_step(&mut self, solution: &DVector<f64>) -> Option<DVector<f64>> {
        let residual = real_residual::beyond_rounding(&self.eq, solution)?;
        self.solve_for(residual)
    }

    /// How far the equations still move `solution`.
    pub(crate) fn newton_step(&mut self, solution: &DVector<f64>) -> Option<DVector<f64>> {
        let residual = real_residual::correction_rhs(&self.eq, solution)?;
        self.solve_for(residual)
    }

    fn solve_for(&mut self, residual: DVector<f64>) -> Option<DVector<f64>> {
        let rhs = std::mem::replace(&mut self.eq.rhs, residual);
        let step = self.solve_dc();
        self.eq.rhs = rhs;
        step.ok()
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

fn solve_real_verified(
    original: &EquationSystem,
    factor: &mut Option<RealFactor>,
    solve_scaled: impl FnOnce(&EquationSystem) -> Result<DVector<f64>>,
) -> Result<DVector<f64>> {
    solve_verified(
        &original.rhs,
        factor,
        RealFactor::solve,
        |x| real_residual::verify_candidate(original, x),
        |x| real_residual::correction_rhs(original, x),
        || solve_scaled(&equilibrate(original)?).ok(),
        |x, correction| real_residual::residual_is_rounding(original, x, correction),
    )
}

pub(super) fn solve_ac_verified(
    original: &impl real_residual::AcSystem,
    solve: impl Fn(&DVector<Complex64>) -> Result<DVector<Complex64>>,
) -> Result<DVector<Complex64>> {
    solve_ac_checked(original, solve, |x, correction| {
        real_residual::ac_residual_is_rounding(original, x, correction)
    })
}

/// Like [`solve_ac_verified`] for shortcuts around the pivoted LU. Those
/// must leave a doubtful solution to it.
#[cfg(any(test, feature = "experimental-ac-scalar"))]
pub(super) fn solve_ac_shortcut(
    original: &impl real_residual::AcSystem,
    solve: impl Fn(&DVector<Complex64>) -> Result<DVector<Complex64>>,
) -> Result<DVector<Complex64>> {
    solve_ac_checked(original, solve, |_, _| false)
}

fn solve_ac_checked(
    original: &impl real_residual::AcSystem,
    solve: impl Fn(&DVector<Complex64>) -> Result<DVector<Complex64>>,
    accept: impl Fn(&DVector<Complex64>, &DVector<Complex64>) -> bool,
) -> Result<DVector<Complex64>> {
    solve_verified(
        original.rhs(),
        &mut Some(solve),
        |solve, rhs| solve(rhs),
        |x| real_residual::verify_ac_candidate(original, x),
        |x| real_residual::ac_correction_rhs(original, x),
        || None,
        accept,
    )
}

fn solve_verified<T: nalgebra::ComplexField, F>(
    rhs: &DVector<T>,
    factor: &mut Option<F>,
    solve: impl Fn(&F, &DVector<T>) -> Result<DVector<T>>,
    verify: impl Fn(&mut DVector<T>) -> Result<()>,
    correction_rhs: impl Fn(&DVector<T>) -> Option<DVector<T>>,
    fallback: impl FnOnce() -> Option<DVector<T>>,
    // Given the solution and its last correction.
    accept: impl Fn(&DVector<T>, &DVector<T>) -> bool,
) -> Result<DVector<T>> {
    let lu = factor.as_ref().expect("factorized before verification");
    let mut solution = solve(lu, rhs)?;
    let Err(error) = verify(&mut solution) else {
        return Ok(solution);
    };
    // Keep factorization and non-finite-solution refusals. Pivoting again
    // after either can hide an exact row dependency behind rounding.
    if solution.len() != rhs.len() || solution.iter().any(|value| !value.is_finite()) {
        return Err(error);
    }

    // Floating sources can leave a reference only picovolts from ground.
    // Reuse the factorization for A dx = b - Ax to recover digits lost
    // during elimination. Bound retries and check all original rows.
    let mut correction = None;
    for _ in 0..2 {
        let Some(residual) = correction_rhs(&solution) else {
            break;
        };
        let Ok(delta) = solve(lu, &residual) else {
            break;
        };
        if delta.len() != rhs.len() || delta.iter().any(|value| !value.is_finite()) {
            break;
        }
        let candidate = &solution + &delta;
        let changed = candidate != solution;
        correction = Some(delta);
        if !changed {
            break;
        }
        solution = candidate;
        if verify(&mut solution).is_ok() {
            return Ok(solution);
        }
    }
    // Release the original LU before retrying. Row scaling depends on the
    // current RHS, so the scaled factors must never serve another drive.
    *factor = None;
    if let Some(mut candidate) = fallback() {
        if verify(&mut candidate).is_ok() {
            return Ok(candidate);
        }
    }
    if correction.is_some_and(|correction| accept(&solution, &correction)) {
        return Ok(solution);
    }
    Err(error)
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

    pub fn stamp_ac_operating_point(circuit: &Circuit, omega: f64, state: &ElementState) -> Self {
        Self::stamp_complex(circuit, omega, Some(state))
    }

    fn stamp_complex(circuit: &Circuit, omega: f64, state: Option<&ElementState>) -> Self {
        let num_nodes = circuit.node_count();
        let matrix_size = num_nodes.saturating_sub(1);
        let mut matrix = Self::new(matrix_size);
        matrix.eq.reserve_intrinsic_nodes(circuit.intrinsic_nodes());
        matrix.stamp_error =
            prepare_devices(circuit, |name| matrix.eq.register_branch_current(name));
        let behavioral = match prepare_ac_stamps(circuit, &mut matrix.eq) {
            Ok(stamps) => stamps,
            Err(message) => {
                matrix.stamp_error = Some(message);
                return matrix;
            }
        };

        if matrix.stamp_error.is_some() {
            return matrix;
        }
        if let Some(message) = missing_control(circuit, |name| matrix.eq.branch_current_index(name))
        {
            matrix.stamp_error = Some(message);
            return matrix;
        }

        // An explicit anode keeps A(ω) = G + jωE for pole-zero analysis
        // and gives noise and distortion access to the actual junction.
        // Allocate even at ω = 0 so every frequency has the same layout.
        use crate::circuit::elements::Diode;
        matrix
            .eq
            .register_diode_anodes(circuit.elements().iter().enumerate().filter_map(
                |(id, elem)| {
                    let diode = elem.as_any().downcast_ref::<Diode>()?;
                    (diode.rs > 0.0 && diode.has_storage()).then_some(id)
                },
            ));
        for (element_id, elem) in circuit.elements().iter().enumerate() {
            if let Some(stamp) = behavioral.get(&element_id) {
                stamp.stamp_ac(&mut matrix.eq);
            } else if let Some((anode, diode)) = matrix
                .eq
                .diode_anode(element_id)
                .zip(elem.as_any().downcast_ref::<Diode>())
            {
                let vd = state
                    .and_then(|s| s.diode_state(element_id))
                    .map_or(0.7, |s| s.voltage);
                let (gj, cj) = diode.small_signal_junction(vd);
                matrix.eq.stamp_admittance(
                    diode.node_p,
                    anode,
                    Complex64::new(diode.rs.recip(), 0.0),
                );
                matrix
                    .eq
                    .stamp_admittance(anode, diode.node_n, Complex64::new(gj, omega * cj));
            } else if let Some(state) = state {
                elem.stamp_ac_operating_point(&mut matrix.eq, omega, state, element_id);
            } else if matrix.eq.intrinsic_nodes(element_id).is_some() {
                // The reserved nodes are found by the position of the element.
                let unbiased = ElementState::new();
                elem.stamp_ac_operating_point(&mut matrix.eq, omega, &unbiased, element_id);
            } else {
                elem.stamp_ac(&mut matrix.eq, omega);
            }
        }
        matrix.eq.add_gmin_shunts();

        matrix
    }

    pub fn solve_ac(&mut self) -> Result<DVector<Complex64>> {
        self.solve_complex(self.config.should_use_sparse(self.eq.num_nodes), None)
    }

    /// An AC sweep can keep one sparse solver across newly stamped matrices.
    pub(crate) fn solve_ac_with_workspace(
        &mut self,
        workspace: &mut SparseSolver,
    ) -> Result<DVector<Complex64>> {
        self.solve_complex(
            self.config.should_use_sparse(self.eq.num_nodes),
            Some(workspace),
        )
    }

    pub fn solve_ac_sparse(&mut self) -> Result<DVector<Complex64>> {
        self.solve_complex(true, None)
    }

    /// Analyses that inspect the matrix directly must also surface any
    /// behavioral lowering error, before using a partially stamped system.
    pub(crate) fn into_checked_equations(self) -> Result<ComplexEquationSystem> {
        self.validate_complex()?;
        Ok(self.eq)
    }

    fn validate_complex(&self) -> Result<()> {
        if let Some(message) = &self.stamp_error {
            return Err(SpicError::Analysis(message.clone()));
        }
        let n = self.eq.num_nodes;
        if self.eq.rhs.len() != n || self.eq.node_unknowns > n {
            return Err(SpicError::Solver(
                "inconsistent AC system dimensions".into(),
            ));
        }
        if self.eq.rhs.iter().any(|value| !value.is_finite()) {
            return Err(SpicError::Solver("non-finite AC right-hand side".into()));
        }
        for (row, column, value) in self.eq.sparse_entries() {
            if row >= n || column >= n {
                return Err(SpicError::Solver(format!(
                    "AC matrix entry ({row}, {column}) is outside its {n} by {n} dimensions"
                )));
            }
            if !value.is_finite() {
                return Err(SpicError::Solver(format!(
                    "non-finite AC matrix entry ({row}, {column})"
                )));
            }
        }
        Ok(())
    }

    fn solve_complex(
        &mut self,
        sparse: bool,
        workspace: Option<&mut SparseSolver>,
    ) -> Result<DVector<Complex64>> {
        self.validate_complex()?;
        let n = self.eq.num_nodes;
        if n == 0 {
            return Ok(DVector::zeros(0));
        }

        if sparse {
            let solver = workspace.unwrap_or_else(|| {
                self.sparse_solver
                    .get_or_insert_with(|| SparseSolver::new(n))
            });
            if solver.n() != n {
                solver.invalidate();
            }
            let solve = solver.factor_complex_entries(n, self.eq.sparse_entries())?;
            solve_ac_verified(&self.eq, move |rhs| Ok(solve(rhs)))
        } else {
            let lu = self.eq.dense_matrix().lu();
            solve_ac_verified(&self.eq, move |rhs| {
                lu.solve(rhs).ok_or(SpicError::SingularMatrix)
            })
        }
    }

    pub fn invalidate_sparse(&mut self) {
        if let Some(solver) = &mut self.sparse_solver {
            solver.invalidate();
        }
    }
}
