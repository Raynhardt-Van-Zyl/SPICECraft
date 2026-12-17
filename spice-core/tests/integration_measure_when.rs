use nalgebra::DVector;
use spice_core::{
    analysis::{
        measure::{AnalysisKind, Edge},
        MeasureEvaluator, MeasureType, Measurement, TransientResult,
    },
    circuit::Circuit,
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    parser::parse_prepared_netlist,
    SpicError,
};

fn evaluator(lines: &[&str]) -> MeasureEvaluator {
    let mut evaluator = MeasureEvaluator::new();
    for query in lines {
        evaluator
            .add_measurement(Measurement::from_directive(&format!(".MEAS TRAN {query}")).unwrap());
    }
    evaluator
}

#[test]
fn selectors_preserve_probe_spelling_and_parse_exact_spice_literals() {
    let request = Measurement::from_directive(
        ".measure tRaN XValue fInD v ( Out , Ref ) WhEn V(X1.In, Ref) = -1.25e2mV tD = 2.25us Rise=last ; comment",
    ).unwrap();
    assert_eq!(request.name, "XValue");
    assert_eq!(request.analysis_type, AnalysisKind::Tran);
    assert_eq!(request.expr, "V(Out,Ref)");
    let MeasureType::When { condition, find } = request.measure_type else {
        panic!("expected WHEN")
    };
    assert_eq!(find.as_deref(), Some("V(Out,Ref)"));
    assert_eq!(condition.probe, "V(X1.In,Ref)");
    assert_eq!(condition.threshold, -0.125);
    assert_eq!(condition.count, None);
    assert_eq!(condition.delay, Some(2.25e-6));
    assert!(matches!(condition.edge, Edge::Rising));
}

#[test]
fn malformed_or_ambiguous_conditions_are_parse_errors() {
    for invalid in [
        "V(a)",
        "V(a) 1",
        "V(a)==2",
        "V(a)>2",
        "V(a)=V(b)",
        "V(a)=1 + 1",
        "V(a)=1e-999",
        "V(a)=inf",
        "V(a)=NaN",
        "V(a)=1e309",
        "V(a)={level}",
        "V(a,)=1",
        "I(a,b)=1",
        "V(a)=1 RISE=0",
        "V(a)=1 CROSS=-1",
        "V(a)=1 FALL=1.2",
        "V(a)=1 CROSS=1k",
        "V(a)=1 RISE=999999999999999999999999",
        "V(a)=1 CROSS=",
        "V(a)=1 FALL=lastly",
        "V(a)=1 fall=1 RISE=2",
        "V(a)=1 rise=1 RISE=1",
        "V(a)=1 CROSS=LAST TD=1n CROSS=3",
        "V(a)=1 TD=-1p",
        "V(a)=1 TD=nan",
        "V(a)=1 TD=0 td=0",
        "V(a)=1 FROM=1",
        "V(a)=1 trailing",
    ] {
        for prefix in ["WHEN", "FIND V(out) WHEN"] {
            let line = format!(".MEAS TRAN test {prefix} {invalid}");
            assert!(
                matches!(Measurement::from_directive(&line), Err(SpicError::Parse(_))),
                "{line}"
            );
        }
    }
    for line in [
        ".MEAS AC x WHEN V(out)=1 TD=0",
        ".MEAS AC x FIND V(a) WHEN V(out)=1 RISE=1 TD=1",
        ".MEAS TRAN x FIND V(a)WHEN V(out)=1",
        ".MEAS TRAN x FIND V(a) WHEN",
        ".MEAS TRAN x FIND V(a) AT=1 WHEN V(out)=1",
    ] {
        assert!(Measurement::from_directive(line).is_err(), "{line}");
    }
}

#[test]
fn inferred_reports_measure_adaptive_transients_and_both_probe_polarities() {
    let deck = ".TITLE triangle\nV1 in 0 PWL(0 0 2u 2 4u 0 6u 2 8u 0)\n\
        V2 sig 0 PWL(0 0 8u 16)\nV3 ref 0 PWL(0 0 8u 4)\n.TRAN 370n 8u\n\
        .MEAS TRAN first WHEN V(in)=1\n\
        .MEAS TRAN reverse WHEN V(0,in)=-1 RISE=LAST\n\
        .MEAS TRAN sample FIND V(sig,ref) WHEN V(in,0)=1 RISE=2\n\
        .MEAS TRAN inverted FIND V(ref,sig) WHEN V(in)=1 CROSS=2\n.END\n";
    let prepared = parse_prepared_netlist(deck).unwrap().without_source_text();
    let mut session = SimulationSession::from_prepared(prepared).unwrap();
    let RunOutput::Measurements { results, .. } = session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected measurement report")
    };
    assert_eq!(results.len(), 4);
    for (measurement, (name, expected)) in results.iter().zip([
        ("first", 1e-6),
        ("reverse", 7e-6),
        ("sample", 7.5),
        ("inverted", -4.5),
    ]) {
        assert_eq!(measurement.name, name);
        assert!(
            (measurement.value - expected).abs() < 1e-12,
            "{measurement:?}"
        );
    }
}

#[test]
fn exact_hits_count_once_and_delay_filters_the_interpolated_time() {
    let trace = TransientResult {
        time_points: vec![0., 1., 2., 3., 4., 5., 6., 7.],
        voltages: [0., 1., 1., 2., 0., 1., 0., 1.]
            .map(|v| DVector::from_element(1, v))
            .into(),
    };
    let mut evaluator = evaluator(&[
        "a WHEN V(x)=1",
        "b WHEN V(x)=1 TD=1",
        "c WHEN V(x)=1 CROSS=1 TD=3.49",
        "d WHEN V(x)=1 TD=3.5 RISE=1",
        "e WHEN V(x)=1 CROSS=4",
        "f WHEN V(x)=1 FALL=LAST",
    ]);
    let results = evaluator.evaluate_transient(&trace);
    let values: Vec<_> = results.into_iter().map(|r| r.value).collect();
    assert_eq!(values, [1., 3.5, 3.5, 5., 7., 3.5]);
}

#[test]
fn find_interpolates_the_signal_on_the_same_nonuniform_segment() {
    let mut circuit = Circuit::default();
    circuit.get_or_create_node("in");
    circuit.get_or_create_node("out");
    let mut trace = TransientResult {
        time_points: vec![1., 2., 6., 9.],
        voltages: [[0., 0.], [2., 1.], [-2., 8.], [2., 10.]]
            .map(|v| DVector::from_vec(v.into()))
            .into(),
    };
    let mut evaluator = evaluator(&[
        "fall WHEN V(in)=1 FALL=1",
        "last FIND V(out) WHEN V(in)=1 CROSS=LAST",
    ]);
    evaluator.add_measurement(Measurement::new_find_when(
        "legacy",
        "V(out)",
        "V(in)=1",
        Edge::Falling,
    ));
    evaluator
        .evaluate_transient_with_circuit(&circuit, &trace)
        .unwrap();
    assert_eq!(evaluator.get_result("fall"), Some(3.));
    assert_eq!(evaluator.get_result("last"), Some(9.5));
    assert_eq!(evaluator.get_result("legacy"), Some(2.75));

    trace.time_points = vec![1., 1.0_f64.next_up()];
    trace.voltages = vec![
        DVector::from_vec(vec![-f64::MAX, 0.]),
        DVector::from_vec(vec![f64::MAX, 4.]),
    ];
    evaluator.measurements =
        vec![Measurement::from_directive(".MEAS TRAN mid FIND V(out) WHEN V(in)=0").unwrap()];
    evaluator
        .evaluate_transient_with_circuit(&circuit, &trace)
        .unwrap();
    assert_eq!(evaluator.get_result("mid"), Some(2.));
}

#[test]
fn errors_clear_the_cache_even_after_a_valid_edge() {
    let mut circuit = Circuit::default();
    circuit.get_or_create_node("x");
    let mut trace = TransientResult {
        time_points: vec![0., 1., 2.],
        voltages: [1., 0., 2.].map(|v| DVector::from_element(1, v)).into(),
    };
    let mut evaluator = evaluator(&["ok WHEN V(x)=1"]);
    evaluator
        .evaluate_transient_with_circuit(&circuit, &trace)
        .unwrap();
    assert_eq!(evaluator.get_result("ok"), Some(1.5));
    for query in [
        "WHEN V(missing)=1",
        "FIND V(missing) WHEN V(x)=1",
        "WHEN V(x)=1 CROSS=2",
        "WHEN V(x)=1 FALL=LAST",
        "WHEN V(x)=1 TD=3",
    ] {
        evaluator.add_measurement(
            Measurement::from_directive(&format!(".MEAS TRAN bad {query}")).unwrap(),
        );
        assert!(
            evaluator
                .evaluate_transient_with_circuit(&circuit, &trace)
                .is_err(),
            "{query}"
        );
        assert!(evaluator.results.is_empty());
        evaluator.measurements.pop();
    }
    trace.voltages.push(DVector::from_element(1, f64::NAN));
    trace.time_points.push(3.);
    assert!(evaluator
        .evaluate_transient_with_circuit(&circuit, &trace)
        .is_err());
    trace.voltages[3][0] = 0.;
    trace.time_points[3] = 2.;
    assert!(evaluator
        .evaluate_transient_with_circuit(&circuit, &trace)
        .is_err());
}

#[test]
fn legacy_rise_and_fall_requests_select_one_based_arrival_times() {
    let mut evaluator = MeasureEvaluator::new();
    for (name, measure_type) in [
        (
            "second_rise",
            MeasureType::Rise {
                count: 2,
                threshold: 0.5,
            },
        ),
        (
            "first_fall",
            MeasureType::Fall {
                count: 1,
                threshold: 0.5,
            },
        ),
    ] {
        evaluator.add_measurement(Measurement {
            name: name.to_owned(),
            expr: "V(out)".to_owned(),
            analysis_type: AnalysisKind::Tran,
            measure_type,
        });
    }
    let trace = TransientResult {
        time_points: vec![0., 1., 2., 5.],
        voltages: [0., 1., 0., 1.].map(|v| DVector::from_element(1, v)).into(),
    };
    let values = evaluator.evaluate_transient(&trace);
    assert_eq!(values.len(), 2);
    assert_eq!(values[0].value, 3.5);
    assert_eq!(values[1].value, 1.5);
}
