use spice_core::circuit::elements::{
    BehavioralCurrentSource, BehavioralVoltageSource, CCCS, CCVS, VCCS, VCVS,
};
use spice_core::parser::parse_netlist;

#[test]
fn parser_builds_all_controlled_source_families() {
    let circuit = parse_netlist(
        r#"
V1 sense 0 DC 1
R1 sense 0 1k
E1 eout 0 sense 0 2
G1 gout 0 sense 0 1m
F1 fout 0 V1 3
H1 hout 0 V1 4
B1 bv 0 V=5
B2 bi 0 I=1m
"#,
    )
    .unwrap();

    assert!(circuit.elements().iter().any(|e| e.as_any().is::<VCVS>()));
    assert!(circuit.elements().iter().any(|e| e.as_any().is::<VCCS>()));
    assert!(circuit.elements().iter().any(|e| e.as_any().is::<CCCS>()));
    assert!(circuit.elements().iter().any(|e| e.as_any().is::<CCVS>()));
    assert!(circuit
        .elements()
        .iter()
        .any(|e| e.as_any().is::<BehavioralVoltageSource>()));
    assert!(circuit
        .elements()
        .iter()
        .any(|e| e.as_any().is::<BehavioralCurrentSource>()));
}
