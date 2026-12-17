use spice_core::{
    analysis::{measure::AnalysisKind, parse_fourier_directive},
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    parser::{parse_netlist_document, parse_netlist_full, parse_prepared_netlist},
};

const RAMP: &str = include_str!("../examples/ramp_measurements.cir");
const TONE: &str = "Va a 0 SIN(0 3 1k)\nVb b 0 SIN(0 1 1k)\n";

#[test]
fn measurements_share_the_requested_transient_window_without_source_text() {
    let mut document = parse_netlist_document(RAMP).unwrap();
    document.source_text.clear();
    let prepared = parse_prepared_netlist(RAMP).unwrap().without_source_text();
    for mut session in [
        SimulationSession::from_netlist(RAMP).unwrap(),
        SimulationSession::from_prepared(prepared).unwrap(),
        SimulationSession::from_document(&document).unwrap(),
        SimulationSession::from_parsed(parse_netlist_full(RAMP).unwrap()).unwrap(),
    ] {
        let RunOutput::Measurements { analysis, results } =
            session.run(AnalysisRequest::Infer).unwrap()
        else {
            panic!("expected one measurement report");
        };
        assert_eq!(analysis, AnalysisKind::Tran);
        // Only 0.2 to 1 ms is retained. The differential voltage ranges
        // from 0.4 to 2 V. FIND uses the reversed polarity and absolute time.
        let expected = [
            ("mean", 1.2),
            ("rms", ((0.4_f64.powi(2) + 0.4 * 2.0 + 4.0) / 3.0).sqrt()),
            ("sample", -0.75),
            ("area", 0.00096),
            ("middle", 1.125),
        ];
        assert_eq!(results.len(), expected.len());
        for (result, (name, value)) in results.iter().zip(expected) {
            assert_eq!(result.name, name);
            assert!((result.value - value).abs() < 1e-11, "{result:?}");
        }
        // An explicit plot request still returns the original data.
        let plot = AnalysisRequest::infer_from_specs(session.analyses());
        assert!(matches!(
            session.run(plot).unwrap(),
            RunOutput::Transient { .. }
        ));
    }
}

#[test]
fn ac_reports_subtract_complex_phasors_before_measuring() {
    let deck = ".TITLE phase cancellation\nVa a 0 AC 3\nVb b 0 AC 4 90\n.MEASURE AC diff MAX V(a, b)\n.AC DEC 2 1 100\n.MEAS AC bMin MIN V(b)\n";
    let mut session = SimulationSession::from_netlist(deck).unwrap();
    let RunOutput::Measurements { analysis, results } =
        session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected AC measurements");
    };
    assert_eq!(analysis, AnalysisKind::Ac);
    assert_eq!(results.len(), 2);
    assert!((results[0].value - 5.).abs() < 1e-10);
    assert!((results[1].value - 4.).abs() < 1e-10);
}

#[test]
fn fourier_uses_the_retained_window_and_differential_probe() {
    let deck = format!("{TONE}.four 1k V(a, b) ; use both terminals\n.TRAN 5u 5m 1m 5u\n");
    let mut session = SimulationSession::from_netlist(&deck).unwrap();
    let RunOutput::Fourier {
        node,
        sample_count,
        result,
        ..
    } = session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected a Fourier report");
    };
    assert_eq!(node, "V(a,b)");
    let RunOutput::Transient {
        result: transient, ..
    } = session
        .run(AnalysisRequest::infer_from_specs(session.analyses()))
        .unwrap()
    else {
        panic!("expected a transient plot");
    };
    assert_eq!(sample_count, transient.time_points.len());
    assert_eq!(result.harmonics.len(), 10);
    let fundamental = &result.harmonics[0];
    assert_eq!(fundamental.frequency, 1000.);
    assert!(
        (fundamental.amplitude - 2.).abs() < 0.002,
        "{fundamental:?}"
    );
    assert!((fundamental.phase_degrees + 90.).abs() < 0.05);
    assert!(result.thd_percent < 0.02, "{}", result.thd_percent);
    assert_eq!(
        parse_fourier_directive(".FOUR V(a) 1000 3"),
        Some(("V(a)".into(), 1000., 3))
    );
}

#[test]
fn invalid_reports_do_not_fall_back_to_a_plot() {
    for directives in [
        ".MEAS TRAN v AVG V(a)",
        ".AC LIN 2 0 1\n.MEAS TRAN v AVG V(a)",
        ".TRAN 10u 1m\n.MEAS AC v MAX V(a)",
        ".TRAN 10u 1m\n.MEAS TRAN lo MIN V(a)\n.MEAS TRAN LO MAX V(a)",
        ".TRAN 10u 1m\n.MEAS TRAN hi MAX V(a)\n.MEAS TRAN lo MIN V(no_such_node)",
        ".TRAN 10u 1m 0.5m\n.MEAS TRAN late FIND V(a) AT=1u",
        ".TRAN 10u 1m\n.TRAN 20u 1m\n.MEAS TRAN hi MAX V(a)",
        ".TRAN 10u 1m\n.MEAS TRAN hi MAX V(a)\n.FOUR 1k V(a)",
        ".TRAN 10u 1m\n.FOUR 1k V(a)\n.FOUR 1k V(b)",
        ".AC LIN 2 0 1\n.FOUR 1k V(a)",
        ".TRAN 10u 1m\n.FOUR 1k V(a) V(b)",
        ".TRAN 10u 1m\n.FOUR -1k V(a)",
        ".TRAN 10u 1m\n.FOUR 1k I(Va)",
        ".TRAN 10u 1m\n.FOUR 1k V(missing)",
    ] {
        let mut session =
            SimulationSession::from_netlist(&format!("{TONE}{directives}\n")).unwrap();
        assert!(session.run(AnalysisRequest::Infer).is_err(), "{directives}");
    }
}
