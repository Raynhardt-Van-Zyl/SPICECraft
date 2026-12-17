use spice_core::{
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    parser::{parse_netlist_full, parse_prepared_netlist},
    SpicError,
};

const DIVIDER: &str = "V1 in 0 9\nR1 in mid 1k\nR2 mid 0 2k\n";

fn sessions(deck: &str) -> [SimulationSession; 3] {
    let prepared = parse_prepared_netlist(deck).unwrap().without_source_text();
    [
        SimulationSession::from_netlist(deck).unwrap(),
        SimulationSession::from_prepared(prepared).unwrap(),
        SimulationSession::from_parsed(parse_netlist_full(deck).unwrap()).unwrap(),
    ]
}

#[test]
fn dc_sensitivities_survive_materialized_and_prepared_netlists() {
    let deck = format!("{DIVIDER}.sens v( mid, 0 ) ; divider\n");
    for mut session in sessions(&deck) {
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
fn differential_sensitivity_preserves_terminal_order_and_sign() {
    for (positive, negative, bias, gain) in [
        ("mid", "in", -3., -1. / 3.),
        ("in", "mid", 3., 1. / 3.),
        ("0", "mid", -6., -2. / 3.),
        ("mid", "mid", 0., 0.),
    ] {
        let deck = format!("{DIVIDER}.sEnS v ( {positive} , {negative} ) ; signed difference\n");
        for mut session in sessions(&deck) {
            for request in [
                AnalysisRequest::Infer,
                AnalysisRequest::DifferentialSensitivity {
                    output_positive: positive.into(),
                    output_negative: negative.into(),
                },
            ] {
                let RunOutput::Sensitivity { result } = session.run(request).unwrap() else {
                    panic!("expected voltage sensitivity");
                };
                assert_eq!(result.output_node, format!("V({positive},{negative})"));
                assert!((result.output_voltage - bias).abs() < 1e-8);
                let supply = &result.sensitivities[0];
                assert_eq!(supply.element_name, "V1");
                assert!((supply.sensitivity - gain).abs() < 1e-9);
            }
        }
    }
}

#[test]
fn current_sensitivity_resolves_a_hierarchical_voltage_source() {
    let deck = "V1 in 0 9\nR1 in mid 1k\nXtap mid sensor\n\
                .subckt sensor a\nVsense a b 0\nR2 b 0 2k\n.ends\n\
                .sens i ( XTAP.vSense ) ; 3 mA through Vsense\n";
    for mut session in sessions(deck) {
        for request in [
            AnalysisRequest::Infer,
            AnalysisRequest::CurrentSensitivity {
                output_source: "Xtap.Vsense".into(),
            },
        ] {
            let RunOutput::CurrentSensitivity { result } = session.run(request).unwrap() else {
                panic!("expected current sensitivity");
            };
            assert_eq!(result.output_source, "Xtap.Vsense");
            assert!((result.output_current - 3e-3).abs() < 1e-11);
            let supply = result
                .sensitivities
                .iter()
                .find(|s| s.element_name == "V1")
                .unwrap();
            assert!((supply.sensitivity - 1. / 3000.).abs() < 1e-12);
        }
    }
}

#[test]
fn malformed_sensitivity_probes_are_parse_errors() {
    for operand in [
        "",
        "V()",
        "V(0)",
        "V(0,0)",
        "V(mid,)",
        "V(,mid)",
        "V(mid,in,0)",
        "V(mid,in) V1",
        "V(mid) AC LIN 3 1 100",
        "I()",
        "I V1",
        "I(V1",
        "I(V1))",
        "I(V1,0)",
        "I(V 1)",
        "I(V(in))",
        "I({V1})",
        "I(V1) V(in)",
        "I(V1) AC LIN 3 1 100",
    ] {
        let mut session =
            SimulationSession::from_netlist(&format!("{DIVIDER}.SENS {operand}\n")).unwrap();
        assert!(
            matches!(session.run(AnalysisRequest::Infer), Err(SpicError::Parse(msg)) if msg.contains(".SENS")),
            "{operand}"
        );
        assert!(session.run(AnalysisRequest::OperatingPoint).is_ok());
    }
}

#[test]
fn unresolved_sensitivity_requests_do_not_return_a_bias() {
    for operand in [
        "V(missing)",
        "V(mid,missing)",
        "V(missing,in)",
        "I(R1)",
        "I(missing)",
    ] {
        let mut session =
            SimulationSession::from_netlist(&format!("{DIVIDER}.SENS {operand}\n")).unwrap();
        assert!(session.run(AnalysisRequest::Infer).is_err(), "{operand}");
        assert!(session.run(AnalysisRequest::OperatingPoint).is_ok());
    }
}
