use spice_core::circuit::elements::{Capacitor, Resistor};
use spice_core::parser::parse_netlist;

#[test]
fn parser_applies_spice_suffixes_and_params() {
    let circuit = parse_netlist(
        r#"
.param rload=4.7k cval=10n
V1 in 0 DC 5
R1 in out {rload}
C1 out 0 {cval}
"#,
    )
    .unwrap();
    let resistor = circuit
        .elements()
        .iter()
        .find_map(|e| e.as_any().downcast_ref::<Resistor>())
        .unwrap();
    let capacitor = circuit
        .elements()
        .iter()
        .find_map(|e| e.as_any().downcast_ref::<Capacitor>())
        .unwrap();

    assert_eq!(resistor.value, 4700.0);
    assert_eq!(capacitor.value, 10e-9);
}

#[test]
fn parser_handles_legacy_extra_zero_passive_value() {
    let circuit = parse_netlist("R1 a 0 0 2.2k").unwrap();
    assert_eq!(circuit.elements()[0].get_value(), 2200.0);
}
