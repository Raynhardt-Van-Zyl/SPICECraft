use spice_core::circuit::elements::LossyTransmissionLine;
use spice_core::parser::parse_netlist;

#[test]
fn parser_skips_control_and_model_lines_during_assembly() {
    let circuit = parse_netlist(
        r#"
.control
run
.endc
.model dm d
V1 in 0 DC 1
R1 in 0 1k
.op
"#,
    )
    .unwrap();

    assert_eq!(circuit.elements().len(), 2);
}

#[test]
fn parser_builds_lossy_line_from_named_parameters() {
    let circuit = parse_netlist("O1 a 0 b 0 R=10 L=1u G=1n C=1p LEN=2").unwrap();
    let line = circuit
        .elements()
        .iter()
        .find_map(|e| e.as_any().downcast_ref::<LossyTransmissionLine>())
        .unwrap();

    assert_eq!(line.r, 10.0);
    assert_eq!(line.l, 1e-6);
    assert_eq!(line.g, 1e-9);
    assert_eq!(line.c, 1e-12);
    assert_eq!(line.length, 2.0);
}
