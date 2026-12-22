use nalgebra::{Const, DVector, Dyn, VecStorage};
use num_complex::Complex64;
use spice_core::{
    circuit::{elements::VoltageSource, Element, ElementState, ElementType},
    parser::parse_netlist,
    solver::{MNAMatrix, MNAMatrixComplex},
    stamping::{ComplexEquationSystem, EquationSystem},
};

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

#[test]
fn branch_registration_reuses_spare_storage_and_preserves_every_rhs_entry() {
    const COUNT: usize = 256;
    fn reserved<T: nalgebra::Scalar>(initial: T) -> DVector<T> {
        let mut values = Vec::with_capacity(COUNT + 1);
        values.push(initial);
        DVector::from_vec_storage(VecStorage::new(Dyn(1), Const::<1>, values))
    }

    let mut dc = EquationSystem::new(1);
    let mut ac = ComplexEquationSystem::new(1);
    dc.rhs = reserved(-1.);
    ac.rhs = reserved(Complex64::new(-1., 2.));
    for i in 1..=COUNT {
        let name = format!("V{i}");
        assert_eq!(dc.register_branch_current(&name), i);
        assert_eq!(ac.register_branch_current(&name), i);
        assert_eq!(dc.rhs.len(), i + 1);
        assert_eq!(ac.rhs.len(), i + 1);
        assert_eq!(dc.rhs[i], 0.);
        assert_eq!(ac.rhs[i], Complex64::default());
        dc.add_rhs(i, i as f64);
        ac.add_rhs(i, Complex64::new(i as f64, -1.));
        // No new allocation is needed while the original storage has room.
        assert!(dc.rhs.data.as_vec().capacity() > COUNT);
        assert!(ac.rhs.data.as_vec().capacity() > COUNT);
    }
    assert_eq!(dc.rhs[0], -1.);
    assert_eq!(ac.rhs[0], Complex64::new(-1., 2.));
    for i in 1..=COUNT {
        assert_eq!(dc.rhs[i], i as f64);
        assert_eq!(ac.rhs[i], Complex64::new(i as f64, -1.));
    }
}

// A custom source can introduce its own branch after the built-in voltage
// sources and behavioral expressions have already stamped their equations.
struct LateSource(usize);

impl Element for LateSource {
    fn element_type(&self) -> ElementType {
        ElementType::VoltageSource
    }

    fn get_name(&self) -> &str {
        "Vlate"
    }

    fn get_nodes(&self) -> Vec<usize> {
        vec![self.0, 0]
    }

    fn stamp_dc(&self, eq: &mut EquationSystem) {
        eq.register_branch_current(self.get_name());
        VoltageSource::dc(self.get_name(), self.0, 0, 1.).stamp_dc(eq);
    }

    fn stamp_ac(&self, eq: &mut ComplexEquationSystem, omega: f64) {
        eq.register_branch_current(self.get_name());
        VoltageSource::ac(self.get_name(), self.0, 0, 2., 90.).stamp_ac(eq, omega);
    }

    fn stamp_transient(&self, eq: &mut EquationSystem, _: f64, _: &ElementState) {
        self.stamp_dc(eq);
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

#[test]
fn late_branch_preserves_prepared_indices_and_dense_and_sparse_solutions() {
    let mut circuit = parse_netlist(
        "* Late branch\nBcopy copy 0 V={2*V(in)}\nVdrive in 0 DC 3 AC 4\nRload copy out 1k\n",
    )
    .unwrap();
    let out = circuit.get_node_index("out").unwrap();
    circuit.add_element(Box::new(LateSource(out)));
    let mut dc = MNAMatrix::stamp_dc(&circuit);
    let mut ac = MNAMatrixComplex::stamp_ac(&circuit, 1.);
    for (i, name) in ["vdrive", "bcopy", "vlate"].iter().enumerate() {
        assert_eq!(dc.eq.branch_current_index(name), Some(3 + i));
        assert_eq!(ac.eq.branch_current_index(name), Some(3 + i));
    }

    // The copy drives 6 V DC and 8 V AC. Vlate holds the other end of
    // the 1 kΩ load at 1 V DC and 2j V AC, with a 1 pS shunt at out.
    let real = dc.solve_dc().unwrap();
    let complex = ac.solve_ac().unwrap();
    assert!((real[5] - (5e-3 - 1e-12)).abs() < 1e-13);
    assert!((complex[5] - Complex64::new(8e-3, -2e-3 - 2e-12)).norm() < 1e-13);
    assert!((dc.solve_dc_sparse().unwrap() - real).norm() < 1e-12);
    assert!((ac.solve_ac_sparse().unwrap() - complex).norm() < 1e-12);
}
