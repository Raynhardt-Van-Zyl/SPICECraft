use spice_core::analysis::DCAnalysis;
use spice_core::parser::parse_netlist;

#[test]
fn vcvs_solves_gain_from_control_voltage() {
    let circuit = parse_netlist(
        r#"
VIN in 0 DC 1.25
E1 out 0 in 0 4
RLOAD out 0 1k
"#,
    )
    .unwrap();

    let result = DCAnalysis::new().run(&circuit).unwrap();
    let out = circuit.get_node_index("out").unwrap() - 1;

    assert!((result[out] - 5.0).abs() < 1e-6);
}

#[test]
fn vccs_drives_load_from_control_voltage() {
    let circuit = parse_netlist(
        r#"
VIN ctrl 0 DC 2
G1 out 0 ctrl 0 0.001
RLOAD out 0 1k
"#,
    )
    .unwrap();

    let result = DCAnalysis::new().run(&circuit).unwrap();
    let out = circuit.get_node_index("out").unwrap() - 1;

    assert!((result[out] + 2.0).abs() < 1e-6);
}
