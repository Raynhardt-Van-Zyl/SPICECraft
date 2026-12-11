use spice_core::circuit::elements::{Diode, Mosfet, BJT, JFET};

#[test]
fn semiconductor_facade_reexports_common_devices() {
    let diode = Diode::new("D1", 1, 0);
    let mosfet = Mosfet::new("M1", 1, 2, 0, 0);
    let bjt = BJT::new("Q1", 1, 2, 0, 0);
    let jfet = JFET::new("J1", 1, 2, 0);

    assert_eq!(diode.name, "D1");
    assert_eq!(mosfet.name, "M1");
    assert_eq!(bjt.name, "Q1");
    assert_eq!(jfet.name, "J1");
}
