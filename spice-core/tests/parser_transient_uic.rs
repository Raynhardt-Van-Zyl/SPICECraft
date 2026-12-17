use spice_core::{
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    netlist::AnalysisSpec,
    parser::{
        parse_netlist_document, parse_netlist_full, parse_prepared_netlist, AnalysisDirective,
    },
    SpicError,
};

const DECK: &str = "V1 in 0 1\nR1 in out 1k\nC1 out 0 1u\n";

fn check_request(specs: &[AnalysisSpec], start: f64, limit: Option<f64>, expected_uic: bool) {
    let AnalysisRequest::TransientDeck {
        time_step,
        stop_time,
        start_time,
        max_step,
        uic,
    } = AnalysisRequest::infer_from_specs(specs)
    else {
        panic!("expected a deck transient for {specs:?}");
    };
    assert_eq!((time_step, stop_time), (10e-6, 1e-3));
    assert_eq!((start_time, max_step, uic), (start, limit, expected_uic));
}

#[test]
fn uic_round_trips_with_each_optional_window_form_without_source_text() {
    for (card, start, max_step) in [
        (".TRAN 10u 1m UIC", 0., None),
        (".TRANS 10u 1m {BEGIN} uic; comment", 250e-6, None),
        (".tran 10u 1m 0 2u UiC", 0., Some(2e-6)),
        (".tran 10u 1m BEGIN {LIMIT} UIC", 250e-6, Some(2e-6)),
    ] {
        let deck = format!("{DECK}.PARAM BEGIN=250u LIMIT=2u\n{card}\n");
        let mut document = parse_netlist_document(&deck).unwrap();
        document.source_text.clear();
        assert_eq!(
            document.analyses,
            [AnalysisSpec::TransientUic {
                step: 10e-6,
                stop: 1e-3,
                start,
                max_step,
            }]
        );
        let parsed = parse_netlist_full(&deck).unwrap();
        assert_eq!(
            parsed.analyses,
            [AnalysisDirective::TranUic {
                step: 10e-6,
                stop: 1e-3,
                start,
                max_step,
            }]
        );
        let prepared = parse_prepared_netlist(&deck).unwrap().without_source_text();
        for session in [
            SimulationSession::from_document(&document).unwrap(),
            SimulationSession::from_parsed(parsed).unwrap(),
            SimulationSession::from_prepared(prepared).unwrap(),
        ] {
            check_request(session.analyses(), start, max_step, true);
        }
    }
}

#[test]
fn ordinary_transient_decks_request_the_initial_operating_point() {
    for (args, start, limit) in [
        ("; UIC in comment", 0., None),
        ("0", 0., None),
        ("250u 2u", 250e-6, Some(2e-6)),
    ] {
        let deck = format!("{DECK}.TRAN 10u 1m {args}\n");
        let parsed = parse_netlist_document(&deck).unwrap();
        check_request(&parsed.analyses, start, limit, false);
    }
}

#[test]
fn uic_must_be_the_last_argument_and_does_not_bypass_time_validation() {
    for args in [
        "UIC 10u 1m",
        "10u UIC 1m",
        "10u 1m UIC 0",
        "10u 1m 0 UIC 2u",
        "10u 1m 0 2u UIC uic",
        "10u 1m UIC=1",
        "10u 1m startup",
        "10u 1m 0 2u unknown",
        "10u 1m 0 2u 3u UIC",
        "0 1m UIC",
        "10u 0 UIC",
        "10u 1m -1u UIC",
        "10u 1m 1m UIC",
        "10u 1m 0 0 UIC",
    ] {
        let deck = format!("{DECK}.TRAN {args}\n");
        assert!(
            matches!(parse_netlist_document(&deck), Err(SpicError::Parse(message)) if message.contains(".TRAN")),
            "{args}"
        );
    }
}

#[test]
fn unsupported_node_initial_conditions_are_not_silently_ignored() {
    for card in [".IC V(out)=1", ".ic v(out) = 0 v(in) = 1", ".Ic"] {
        let deck = format!("{DECK}{card}\n.TRAN 10u 1m UIC\n");
        assert!(matches!(
            parse_prepared_netlist(&deck),
            Err(SpicError::Parse(message)) if message.contains(".IC")
        ));
        assert!(matches!(
            parse_netlist_full(&deck),
            Err(SpicError::Parse(message)) if message.contains(".IC")
        ));
    }
}

#[test]
fn measurement_and_fourier_reports_accept_uic_plots() {
    let deck = format!("{DECK}.TRAN 10u 1m UIC\n.MEAS TRAN initial FIND V(out) AT=0\n");
    let mut session = SimulationSession::from_netlist(&deck).unwrap();
    let RunOutput::Measurements { results, .. } = session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected a transient measurement");
    };
    assert_eq!(results.len(), 1);
    assert!(results[0].value.abs() < 1e-9);

    let deck = "V1 in 0 SIN(0 1 1k)\nR1 in 0 1k\n.TRAN 5u 3m 1m 5u UIC\n.FOUR 1k V(in)\n";
    let mut session = SimulationSession::from_netlist(deck).unwrap();
    let RunOutput::Fourier { result, .. } = session.run(AnalysisRequest::Infer).unwrap() else {
        panic!("expected a Fourier report");
    };
    assert!((result.harmonics[0].amplitude - 1.).abs() < 0.002);
}
