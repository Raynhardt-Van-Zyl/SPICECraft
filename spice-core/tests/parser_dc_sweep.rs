use spice_core::{
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    netlist::{AnalysisSpec, DcSweepRange},
    parser::{
        parse_netlist_document, parse_netlist_full, parse_prepared_netlist, AnalysisDirective,
    },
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
fn nested_dc_preserves_both_ranges_through_parsing_and_request_inference() {
    let inner = DcSweepRange {
        target: "v1".into(),
        start: 0.,
        stop: 1.,
        step: 0.1,
    };
    let outer = DcSweepRange {
        target: "iBias".into(),
        start: 1e-3,
        stop: 2e-3,
        step: 0.5e-3,
    };
    for card in [
        ".DC v1 0 1 .1 iBias 1m 2m .5m",
        ".dc v1 {n - 2} 'n / 2' {max(.05, .1)} ; inner\n\
         + iBias 'bias / n' {max(bias,\n+ 1m)} {bias / 4} ; outer",
    ] {
        let deck = format!("{DECK}IBIAS 0 in 1m\n.param n=2 bias=2m\n{card}\n");
        let mut document = parse_netlist_document(&deck).unwrap();
        document.source_text.clear();
        assert_eq!(
            document.analyses,
            [AnalysisSpec::NestedDcSweep {
                inner: inner.clone(),
                outer: outer.clone(),
            }]
        );
        let parsed = parse_netlist_full(&deck).unwrap();
        assert_eq!(
            parsed.analyses,
            [AnalysisDirective::NestedDcSweep {
                inner: inner.clone(),
                outer: outer.clone(),
            }]
        );
        let prepared = parse_prepared_netlist(&deck).unwrap().without_source_text();
        for session in [
            SimulationSession::from_parsed(parsed).unwrap(),
            SimulationSession::from_document(&document).unwrap(),
            SimulationSession::from_prepared(prepared).unwrap(),
        ] {
            let AnalysisRequest::NestedDcSweep {
                inner: first,
                outer: second,
            } = AnalysisRequest::infer_from_specs(session.analyses())
            else {
                panic!("expected a nested .DC sweep for {card}");
            };
            assert_eq!(first, inner);
            assert_eq!(second, outer);
        }
    }
}

#[test]
fn nested_dc_retains_signed_resistance_and_temperature_increments() {
    let deck = format!("{DECK}.dc R1 2k 1k -500 TEMP 30 -10 -20\n");
    let document = parse_netlist_document(&deck).unwrap();
    let AnalysisRequest::NestedDcSweep { inner, outer } =
        AnalysisRequest::infer_from_specs(&document.analyses)
    else {
        panic!("expected a nested .DC sweep");
    };
    assert_eq!(inner.target, "R1");
    assert_eq!((inner.start, inner.stop, inner.step), (2000., 1000., -500.));
    assert_eq!(outer.target, "TEMP");
    assert_eq!((outer.start, outer.stop, outer.step), (30., -10., -20.));
}

#[test]
fn malformed_dc_does_not_fall_back_to_zero_values_or_operating_point() {
    for operands in [
        "V1 0 1",
        "V1 0 1 1 V2",
        "V1 0 1 1 V2 0 2",
        "V1 0 1 1 V2 0 2 1 extra",
        "V1 0 1 1 V2 0 2 1 R1 1k 2k 1k",
        "V1 0 1 1 R1 missing 2k 1k",
        "V1 0 1 1 R1 1k {1 / 0} 1k",
        "V1 0 1 1 R1 1k 2k 1e-999",
        "V1 0 1 1 R1 1k 2k {1k / 2",
        "V1 {bad + 1} 1 1 R1 1k 2k 1k",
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
