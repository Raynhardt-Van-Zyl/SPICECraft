use spice_core::parser::{parse_netlist_full, AcSweep, AnalysisDirective};

#[test]
fn parser_collects_analysis_directives_in_order() {
    let parsed = parse_netlist_full(
        r#"
V1 in 0 DC 1 AC 1
R1 in 0 1k
.OP
.DC V1 0 5 1
.AC OCT 4 10 1k
.TRAN 1u 10u
"#,
    )
    .unwrap();

    assert!(matches!(parsed.analyses[0], AnalysisDirective::Op));
    assert!(
        matches!(parsed.analyses[1], AnalysisDirective::Dc { ref source, start, stop, step }
        if source == "V1" && start == 0.0 && stop == 5.0 && step == 1.0)
    );
    assert!(
        matches!(parsed.analyses[2], AnalysisDirective::Ac { sweep: AcSweep::Octave, points: 4, start, stop }
        if start == 10.0 && stop == 1000.0)
    );
    assert!(
        matches!(parsed.analyses[3], AnalysisDirective::Tran { step, stop }
        if (step - 1e-6).abs() < 1e-18 && (stop - 10e-6).abs() < 1e-18)
    );
}
