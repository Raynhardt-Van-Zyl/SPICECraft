use spice_core::solver::mna::{MNAMatrix, SolverConfig};

#[test]
fn solver_config_selects_sparse_at_threshold_when_enabled() {
    let config = SolverConfig::new(4);

    assert!(!config.should_use_sparse(3));
    assert!(config.should_use_sparse(4));
    assert!(!config.with_sparse_disabled().should_use_sparse(100));
}

#[test]
fn mna_matrix_keeps_config_and_can_save_rhs_history() {
    let config = SolverConfig::new(2).with_sparse_disabled();
    let mut matrix = MNAMatrix::with_config(1, config.clone());
    matrix.eq.add_rhs(0, 1.0);

    matrix.save_state();

    assert_eq!(matrix.config.use_sparse, config.use_sparse);
    assert_eq!(matrix.rhs_history.len(), 1);
    assert_eq!(matrix.rhs_history[0][0], 1.0);
}
