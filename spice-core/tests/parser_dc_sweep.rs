use spice_core::{
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    parser::parse_netlist_document,
    SpicError,
};

const DECK: &str = "V1 in 0 1\nR1 in 0 1k\n";

#[test]
fn inferred_dc_scales_literal_suffixes_before_rounding() {
    for (operands, expected) in [
        ("0 9n 3n", [0., 3e-9, 6e-9, 9e-9]),
        ("9n 0 -3n", [9e-9, 6e-9, 3e-9, 0.]),
        ("{(9n)} 0 -(3n)", [9e-9, 6e-9, 3e-9, 0.]),
        ("{OFFSET-1} 9n 3n;comment", [0., 3e-9, 6e-9, 9e-9]),
        ("OFFSET {OFFSET+9} 3", [1., 4., 7., 10.]),
    ] {
        let deck = format!("{DECK}.PARAM OFFSET=1\n .dc V1 {operands}\n");
        let mut session = SimulationSession::from_netlist(&deck).unwrap();
        let RunOutput::DcSweep { result, .. } = session.run(AnalysisRequest::Infer).unwrap() else {
            panic!("expected a DC sweep");
        };
        assert_eq!(result.source_values, expected, "{operands}");
    }
}

#[test]
fn malformed_dc_does_not_fall_back_to_zero_values_or_operating_point() {
    for operands in [
        "V1 0 1",
        "V1 0 1 1 V2 0 2 1",
        "V1 missing 2 1",
        "V1 0 {not_found} 1",
        "V1 0 1 {1/0}",
        "V1 1e-999 1 1",
        "V1 0 1e999 1",
        "V1 0 1 1.2.3",
    ] {
        let deck = format!("{DECK}.DC {operands}\n");
        assert!(
            matches!(parse_netlist_document(&deck), Err(SpicError::Parse(message)) if message.contains(".DC")),
            "{operands}"
        );
        assert!(
            SimulationSession::from_netlist(&deck).is_err(),
            "{operands}"
        );
    }
}
