use spice_core::circuit::elements::JFET;

#[test]
fn jfet_ids_pinches_off_below_vto() {
    let jfet = JFET::new("J1", 1, 2, 0);

    let (off_ids, off_gm, _) = jfet.ids(-3.0, 5.0);
    let (on_ids, on_gm, on_gds) = jfet.ids(0.0, 1.0);

    assert_eq!(off_ids, 0.0);
    assert_eq!(off_gm, 0.0);
    assert!(on_ids > 0.0);
    assert!(on_gm > 0.0);
    assert!(on_gds >= 0.0);
}
