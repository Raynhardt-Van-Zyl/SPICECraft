use spice_core::analysis::DCAnalysis;
use spice_core::parser::parse_netlist;

#[test]
fn cccs_uses_named_voltage_source_branch_current() {
    let circuit = parse_netlist(
        r#"
VS sense 0 DC 1
RS sense 0 1k
F1 out 0 VS 3
RLOAD out 0 1k
"#,
    )
    .unwrap();

    let result = DCAnalysis::new().run(&circuit).unwrap();
    let out = circuit.get_node_index("out").unwrap() - 1;

    assert!((result[out] + 3.0).abs() < 1e-3);
}

#[test]
fn ccvs_uses_named_voltage_source_branch_current() {
    let circuit = parse_netlist(
        r#"
VS sense 0 DC 1
RS sense 0 1k
H1 out 0 VS 2k
RLOAD out 0 1k
"#,
    )
    .unwrap();

    let result = DCAnalysis::new().run(&circuit).unwrap();
    let out = circuit.get_node_index("out").unwrap() - 1;

    assert!((result[out] - 2.0).abs() < 1e-3);
}
