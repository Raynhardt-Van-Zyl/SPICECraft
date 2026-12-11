use nalgebra::DVector;
use num_complex::Complex64;
use spice_core::stamping::{ComplexEquationSystem, EquationSystem};

#[test]
fn equation_system_accumulates_and_removes_zero_entries() {
    let mut eq = EquationSystem::new(2);
    eq.add_matrix(0, 1, 2.0);
    eq.add_matrix(0, 1, -2.0);
    eq.add_rhs(1, 3.0);
    eq.add_rhs(5, 10.0);

    assert!(!eq.matrix_entries.contains_key(&(0, 1)));
    assert_eq!(eq.rhs[1], 3.0);
    assert_eq!(eq.dense_matrix().nrows(), 2);
}

#[test]
fn equation_system_branch_current_indices_are_case_insensitive() {
    let mut eq = EquationSystem::new(1);
    let idx = eq.register_branch_current("V1");

    assert_eq!(idx, 1);
    assert_eq!(eq.register_branch_current("v1"), idx);
    assert_eq!(eq.branch_current_index("V1"), Some(idx));
    assert_eq!(
        eq.branch_current_solution(&DVector::from_vec(vec![5.0, -0.005]))["v1"],
        -0.005
    );
    assert_eq!(
        eq.node_solution(&DVector::from_vec(vec![5.0, -0.005]))
            .len(),
        1
    );
}

#[test]
fn complex_equation_system_mirrors_real_branch_behavior() {
    let mut eq = ComplexEquationSystem::new(1);
    let idx = eq.register_branch_current("L1");
    eq.add_matrix(idx, idx, Complex64::new(0.0, -1.0));
    eq.add_gmin_shunts();

    assert_eq!(eq.branch_current_index("l1"), Some(idx));
    assert_eq!(eq.matrix_entries[&(0, 0)].re, 1e-12);
    assert_eq!(eq.matrix_entries[&(idx, idx)].im, -1.0);
}
