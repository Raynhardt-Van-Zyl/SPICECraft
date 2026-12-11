use spice_core::circuit::elements::{Diode, Mosfet, MosfetPolarity};
use spice_core::parser::parse_netlist;

#[test]
fn parser_applies_diode_and_mosfet_model_cards() {
    let circuit = parse_netlist(
        r#"
D1 out 0 DM
M1 d g s b PM W=8u L=2u
.MODEL DM D IS=2e-12 N=1.5 RS=3
.MODEL PM PMOS VTO=-0.9 KP=11u
"#,
    )
    .unwrap();

    let diode = circuit
        .elements()
        .iter()
        .find_map(|e| e.as_any().downcast_ref::<Diode>())
        .unwrap();
    let mosfet = circuit
        .elements()
        .iter()
        .find_map(|e| e.as_any().downcast_ref::<Mosfet>())
        .unwrap();

    assert_eq!(diode.is, 2e-12);
    assert_eq!(diode.n, 1.5);
    assert_eq!(diode.rs, 3.0);
    assert_eq!(mosfet.model.polarity, MosfetPolarity::Pmos);
    assert_eq!(mosfet.model.vt0, -0.9);
    assert_eq!(mosfet.model.width, 8e-6);
}
