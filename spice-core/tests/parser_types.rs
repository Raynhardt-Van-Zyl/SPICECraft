use spice_core::parser::{AcSweep, AnalysisDirective, ParsedNetlist};

#[test]
fn parser_public_types_are_constructible_for_callers() {
    let parsed = ParsedNetlist {
        circuit: spice_core::circuit::Circuit::default(),
        analyses: vec![AnalysisDirective::Ac {
            sweep: AcSweep::Linear,
            points: 2,
            start: 1.0,
            stop: 2.0,
        }],
        control_block: None,
    };

    assert_eq!(parsed.analyses.len(), 1);
    assert!(parsed.control_block.is_none());
}
