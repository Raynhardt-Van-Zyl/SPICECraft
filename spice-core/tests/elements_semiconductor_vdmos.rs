use spice_core::circuit::elements::{VDMOSModel, VDMOS};

#[test]
fn vdmos_model_defaults_are_power_mosfet_like() {
    let model = VDMOSModel::default();

    assert!(model.vth > 0.0);
    assert!(model.rdson > 0.0);
    assert!(model.qg > 0.0);
}

#[test]
fn vdmos_compute_ids_turns_on_above_threshold() {
    let vdmos = VDMOS::new("M1", 1, 2, 0, 0);

    let (off_ids, _, _) = vdmos.compute_ids(1.0, 5.0, 27.0);
    let (on_ids, gm, gds) = vdmos.compute_ids(5.0, 5.0, 27.0);

    assert!(off_ids <= on_ids);
    assert!(on_ids > 0.0);
    assert!(gm >= 0.0);
    assert!(gds >= 0.0);
}
