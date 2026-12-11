use spice_core::circuit::elements::{
    Element, MagneticCoreModel, MutualInductor, NonlinearMagneticCore,
};
use spice_core::stamping::ComplexEquationSystem;

#[test]
fn mutual_inductor_clamps_coupling_and_stamps_registered_branches() {
    let mutual = MutualInductor::new("K1", "L1", "L2", 1.5).with_mutual_inductance(2e-3);
    let mut eq = ComplexEquationSystem::new(0);
    let l1 = eq.register_branch_current("l1");
    let l2 = eq.register_branch_current("l2");

    mutual.stamp_ac(&mut eq, 1_000.0);

    assert_eq!(mutual.coupling_factor, 1.0);
    assert_eq!(eq.matrix_entries[&(l1, l2)].im, -2.0);
    assert_eq!(eq.matrix_entries[&(l2, l1)].im, -2.0);
}

#[test]
fn nonlinear_magnetic_core_has_odd_bh_response() {
    let core = NonlinearMagneticCore {
        core_model: MagneticCoreModel::default(),
        ..NonlinearMagneticCore::new("core", 1, 0, 1e-3)
    };

    let positive = core.chan_h(10.0);
    let negative = core.chan_h(-10.0);

    assert!(positive > 0.0);
    assert!((positive + negative).abs() < 1e-12);
}
