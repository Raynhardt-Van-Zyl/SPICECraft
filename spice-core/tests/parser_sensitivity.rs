use spice_core::{
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    parser::{parse_netlist_full, parse_prepared_netlist},
};

const DIVIDER: &str = "V1 in 0 9\nR1 in mid 1k\nR2 mid 0 2k\n";

#[test]
fn dc_sensitivities_survive_materialized_and_prepared_netlists() {
    let deck = format!("{DIVIDER}.sens v( mid, 0 ) ; divider\n");
    let prepared = parse_prepared_netlist(&deck).unwrap().without_source_text();
    for mut session in [
        SimulationSession::from_netlist(&deck).unwrap(),
        SimulationSession::from_prepared(prepared).unwrap(),
        SimulationSession::from_parsed(parse_netlist_full(&deck).unwrap()).unwrap(),
    ] {
        let RunOutput::Sensitivity { result } = session.run(AnalysisRequest::Infer).unwrap() else {
            panic!("expected sensitivities");
        };
        assert_eq!(result.output_node, "mid");
        assert!((result.output_voltage - 6.0).abs() < 1e-8);
        let expected = [
            ("V1", 2. / 3., 1.),
            ("R1", -0.002, -1. / 3.),
            ("R2", 0.001, 1. / 3.),
        ];
        assert_eq!(result.sensitivities.len(), expected.len());
        for (sample, (name, derivative, normalized)) in result.sensitivities.iter().zip(expected) {
            assert_eq!(sample.element_name, name);
            assert!((sample.sensitivity - derivative).abs() < 1e-9);
            assert!((sample.normalized_sensitivity - normalized).abs() < 1e-8);
        }
    }
}

#[test]
fn malformed_or_unsupported_sensitivity_requests_do_not_return_a_bias() {
    for operand in [
        "",
        "V()",
        "I(V1)",
        "V(0)",
        "V(mid,in)",
        "V(mid) AC LIN 3 1 100",
        "V(missing)",
    ] {
        let mut session =
            SimulationSession::from_netlist(&format!("{DIVIDER}.SENS {operand}\n")).unwrap();
        assert!(session.run(AnalysisRequest::Infer).is_err(), "{operand}");
        assert!(session.run(AnalysisRequest::OperatingPoint).is_ok());
    }
}
