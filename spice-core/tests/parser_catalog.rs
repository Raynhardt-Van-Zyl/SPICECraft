use spice_core::parser::{parse_netlist_full, AnalysisDirective};

#[test]
fn catalog_scan_collects_params_models_analyses_and_controls_before_assembly() {
    let parsed = parse_netlist_full(
        r#"
.param bias=2
.model dm d(is=3e-12)
V1 in 0 DC {bias}
D1 in 0 dm
.op
.control
run
.endc
"#,
    )
    .unwrap();

    assert!(matches!(
        parsed.analyses.first(),
        Some(AnalysisDirective::Op)
    ));
    assert!(parsed.control_block.is_some());
    assert_eq!(parsed.circuit.elements().len(), 2);
    assert_eq!(parsed.circuit.elements()[0].get_value(), 2.0);
}
