use spice_core::circuit::elements::{Mosfet, MosfetPolarity};

#[test]
fn nmos_ids_turns_on_above_threshold() {
    let mosfet = Mosfet::new("M1", 1, 2, 0, 0);

    let (off_ids, off_gm, _) = mosfet.ids(0.2, 1.0, 0.0);
    let (on_ids, on_gm, on_gds) = mosfet.ids(2.0, 1.0, 0.0);

    assert_eq!(off_ids, 0.0);
    assert_eq!(off_gm, 0.0);
    assert!(on_ids > 0.0);
    assert!(on_gm > 0.0);
    assert!(on_gds >= 0.0);
}

#[test]
fn pmos_ids_uses_negative_polarity() {
    let mut mosfet = Mosfet::new("M2", 1, 2, 3, 3);
    mosfet.model.polarity = MosfetPolarity::Pmos;
    mosfet.model.vt0 = -0.7;

    let (ids, gm, _) = mosfet.ids(-2.0, -1.0, 0.0);

    assert!(ids < 0.0);
    assert!(gm > 0.0);
}
