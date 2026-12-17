use spice_core::{
    analysis::DCAnalysis,
    circuit::elements::{
        BehavioralCurrentSource, BehavioralVoltageSource, MutualInductor, CCCS, CCVS,
    },
    parser::parse_netlist,
};

#[test]
fn test_vcvs_source_is_parsed_and_solved() {
    let netlist = r#"
VIN in 0 DC 2.5
E1 out 0 in 0 2
R1 out 0 1k
"#;

    let circuit = parse_netlist(netlist).unwrap();
    let result = DCAnalysis::new().run(&circuit).unwrap();
    let out_idx = circuit.get_node_index("out").unwrap() - 1;

    assert!((result[out_idx] - 5.0).abs() < 1e-6);
}

#[test]
fn test_existing_dependent_and_behavioral_elements_parse() {
    let netlist = r#"
V1 sense 0 DC 1
R1 sense 0 1k
B1 bv 0 V=5
B2 bi 0 I=1m
F1 fnode 0 V1 2
H1 hnode 0 V1 10
L1 a 0 1m
L2 b 0 2m
K1 L1 L2 0.9
"#;

    let circuit = parse_netlist(netlist).unwrap();

    assert!(circuit
        .elements()
        .iter()
        .any(|element| element.as_any().is::<BehavioralVoltageSource>()));
    assert!(circuit
        .elements()
        .iter()
        .any(|element| element.as_any().is::<BehavioralCurrentSource>()));
    assert!(circuit
        .elements()
        .iter()
        .any(|element| element.as_any().is::<CCCS>()));
    assert!(circuit
        .elements()
        .iter()
        .any(|element| element.as_any().is::<CCVS>()));
    assert!(circuit
        .elements()
        .iter()
        .any(|element| element.as_any().is::<MutualInductor>()));
}

#[test]
fn test_current_controlled_current_source_uses_voltage_source_current() {
    let netlist = r#"
V1 sense 0 DC 1
R1 sense 0 1k
F1 out 0 V1 2
RLOAD out 0 1k
"#;

    let circuit = parse_netlist(netlist).unwrap();
    let result = DCAnalysis::new().run(&circuit).unwrap();
    let out_idx = circuit.get_node_index("out").unwrap() - 1;

    // V1 supplies the sense resistor, so I(V1) into its positive terminal
    // is -1 mA. The F current from out to ground is -2 mA.
    assert!(
        (result[out_idx] - 2.0).abs() < 1e-3,
        "the 1k load should develop +2 V, got {}",
        result[out_idx]
    );
}

#[test]
fn test_current_controlled_voltage_source_uses_voltage_source_current() {
    let netlist = r#"
V1 sense 0 DC 1
R1 sense 0 1k
H1 out 0 V1 1k
RLOAD out 0 1k
"#;

    let circuit = parse_netlist(netlist).unwrap();
    let result = DCAnalysis::new().run(&circuit).unwrap();
    let out_idx = circuit.get_node_index("out").unwrap() - 1;

    // H directly sets V(out) = 1k * I(V1), with I(V1) = -1 mA.
    assert!(
        (result[out_idx] + 1.0).abs() < 1e-3,
        "the transresistance should give -1 V, got {}",
        result[out_idx]
    );
}

#[test]
fn test_current_controlled_source_resolves_forward_voltage_source_reference() {
    let netlist = r#"
F1 out 0 V1 2
RLOAD out 0 1k
V1 sense 0 DC 1
R1 sense 0 1k
"#;

    let circuit = parse_netlist(netlist).unwrap();
    let result = DCAnalysis::new().run(&circuit).unwrap();
    let out_idx = circuit.get_node_index("out").unwrap() - 1;

    assert!(
        (result[out_idx] - 2.0).abs() < 1e-3,
        "forward-referenced V1 should still be used for CCCS sensing, got {}",
        result[out_idx]
    );
}
