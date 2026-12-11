use spice_core::circuit::elements::{BSIM3Model, BSIM3};

#[test]
fn bsim3_default_model_has_positive_physical_parameters() {
    let model = BSIM3Model::default();

    assert!(model.vth0 > 0.0);
    assert!(model.u0 > 0.0);
    assert!(model.tox > 0.0);
}

#[test]
fn bsim3_ids_returns_finite_operating_point_values() {
    let bsim3 = BSIM3::new("M1", 1, 2, 0, 0);

    let (ids, gm, gds) = bsim3.ids(1.2, 1.0, 0.0, 0.0);

    assert!(ids.is_finite());
    assert!(gm.is_finite());
    assert!(gds.is_finite());
}
