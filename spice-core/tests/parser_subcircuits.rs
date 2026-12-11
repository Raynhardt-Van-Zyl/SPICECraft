use spice_core::circuit::elements::Resistor;
use spice_core::netlist::SubcircuitBodyKind;
use spice_core::parser::{parse_netlist, parse_netlist_document};

#[test]
fn parser_flattens_basic_subcircuit_instance() {
    let circuit = parse_netlist(
        r#"
.SUBCKT DIVIDER in out
R1 in out 1k
R2 out 0 1k
.ENDS DIVIDER
V1 vin 0 DC 1
X1 DIVIDER vin vout
"#,
    )
    .unwrap();

    let resistors = circuit
        .elements()
        .iter()
        .filter(|e| e.as_any().is::<Resistor>())
        .count();
    assert_eq!(resistors, 2);
    assert!(circuit.get_node_index("X1.in").is_some());
    assert!(circuit.get_node_index("X1.out").is_some());
}

#[test]
fn parser_document_keeps_subcircuit_body_out_of_top_level_components() {
    let document = parse_netlist_document(
        r#"
.SUBCKT INV a y vdd
M1 y a 0 0 CMOSN W=5u L=1u
M2 y a vdd vdd CMOSP W=10u L=1u
.ENDS
VDD vdd 0 DC 5
X1 in out vdd INV
"#,
    )
    .unwrap();

    assert_eq!(document.subcircuits.len(), 1);
    assert_eq!(document.subcircuits[0].body.len(), 2);
    assert!(matches!(
        document.subcircuits[0].body[0].kind,
        SubcircuitBodyKind::Mosfet
    ));
    assert_eq!(document.subcircuits[0].body[0].name, "M1");
    assert_eq!(
        document
            .components
            .iter()
            .map(|component| component.name.as_str())
            .collect::<Vec<_>>(),
        vec!["VDD", "X1"]
    );
}
