use nalgebra::DVector;
use spice_core::{
    analysis::{MeasureEvaluator, Measurement, TransientResult},
    circuit::Circuit,
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    parser::parse_prepared_netlist,
    SpicError,
};

#[test]
fn inferred_delays_count_each_endpoint_independently() {
    // In microseconds, W rises at 3, 11, 19 and P rises at 2, 10, 18.
    // Each falling crossing is three microseconds after the rising one.
    let deck = ".TITLE Two pulse trains
Vw w 0 PULSE(0 2 2u 2u 2u 1u 8u)
Vp p 0 PULSE(0 2 1u 2u 2u 1u 8u)
Vr ref 0 1
.TRAN 1u 24u
.MEAS TRAN earlier TRIG V(w) VAL=1 RISE=2 TARG V(p) VAL=1 RISE=1
.MEAS TRAN later TRIG V(w) VAL=1 RISE=1 TARG V(p) VAL=1 FALL=1
.MEAS TRAN same TRIG V(w) VAL=1 RISE=2 TARG V(w) VAL=1 CROSS=3
.MEAS TRAN gated_w TRIG V(w) TD=4u RISE=1 VAL=1 TARG V(p) VAL=1 RISE=1
.MEAS TRAN gated_p TRIG V(w) VAL=1 RISE=1 TARG V(p) VAL=1 RISE=1 TD=4u
.MEAS TRAN last_w TRIG V(w) VAL=1 RISE=LAST TARG V(p) VAL=1 RISE=1
.MEAS TRAN last_p TRIG V(w) VAL=1 RISE=1 TARG V(p) VAL=1 CROSS=LAST
.MEAS TRAN zero_level TRIG V(w,ref) RISE=1 TARG V(ref,p) FALL=LAST
.measure tran diff trIg v ( w , ref ) val = -250mV riSe = 1 taRg V(ref,p) Fall=1 VAL=-.5 ; 2.5 - 2.75
.END";
    let prepared = parse_prepared_netlist(deck).unwrap().without_source_text();
    let mut session = SimulationSession::from_prepared(prepared).unwrap();
    let RunOutput::Measurements { results, .. } = session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected a measurement report");
    };
    let expected_us = [
        ("earlier", -9.),
        ("later", 2.),
        ("same", 0.),
        ("gated_w", -9.),
        ("gated_p", 7.),
        ("last_w", -17.),
        ("last_p", 18.),
        ("zero_level", 15.),
        ("diff", -0.25),
    ];
    assert_eq!(results.len(), expected_us.len());
    for (result, (name, delay)) in results.iter().zip(expected_us) {
        assert_eq!(result.name, name);
        assert!((result.value - delay * 1e-6).abs() < 1e-12, "{result:?}");
    }
}

fn waveform() -> (Circuit, TransientResult) {
    let mut circuit = Circuit::default();
    circuit.get_or_create_node("x");
    // Zero crossings are at 0.5 (rise), 2 (fall), and 5 (rise).
    let trace = TransientResult {
        time_points: vec![0., 1., 3., 7.],
        voltages: [-1., 1., -1., 1.]
            .map(|v| DVector::from_element(1, v))
            .into(),
    };
    (circuit, trace)
}

#[test]
fn absolute_times_are_signed_references_and_do_not_gate_crossings() {
    let (circuit, trace) = waveform();
    let mut evaluator = MeasureEvaluator::new();
    let cases = [
        ("TRIG AT=4 TARG V(x) RISE=1", -3.5),
        ("TRIG AT=4 TARG V(x) RISE=1 TD=500m", 1.),
        ("TRIG AT = -1 TARG V(x) FALL=LAST", 3.),
        ("TRIG V(x) FALL=1 TARG AT=-250m", -2.25),
        ("TRIG V(x) CROSS=LAST TARG AT=10", 5.),
        ("TRIG AT=10 TARG AT=-2", -12.),
    ];
    for (i, (query, _)) in cases.iter().enumerate() {
        evaluator.add_measurement(
            Measurement::from_directive(&format!(".MEAS TRAN m{i} {query}")).unwrap(),
        );
    }
    let results = evaluator
        .evaluate_transient_with_circuit(&circuit, &trace)
        .unwrap();
    assert_eq!(results.len(), cases.len());
    for (result, (query, expected)) in results.iter().zip(cases) {
        assert_eq!(result.value, expected, "{query}");
    }
}

#[test]
fn single_trace_evaluation_never_aliases_two_different_probes() {
    let (_, trace) = waveform();
    let mut evaluator = MeasureEvaluator::new();
    for line in [
        ".MEAS TRAN width TRIG V( TARG ) RISE=1 TARG V(TARG) FALL=1",
        ".MEAS TRAN ambiguous TRIG V(x) RISE=1 TARG V(y) FALL=1",
    ] {
        evaluator.add_measurement(Measurement::from_directive(line).unwrap());
    }
    let results = evaluator.evaluate_transient(&trace);
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].name, "width");
    assert_eq!(results[0].value, 1.5);
}

#[test]
fn invalid_or_ambiguous_delay_endpoints_fail_to_parse() {
    for invalid in [
        "",
        "V(x)",
        "V(x) VAL=1",
        "V(x) VAL=1 TD=1",
        "V(x)RISE=1",
        "V(x) RISE=0",
        "V(x) CROSS=-1",
        "V(x) FALL=1.5",
        "V(x) RISE=LASTLY",
        "V(x) RISE=1 CROSS=2",
        "V(x) VAL=1 VAL=2 FALL=1",
        "V(x) RISE=1 TD=0 TD=1",
        "V(x) CROSS=1 TD=-1",
        "V(x) RISE=1 VAL=NaN",
        "V(x) VAL=V(y) FALL=1",
        "I(V1,V2) RISE=1",
        "V(x,) FALL=1",
        "V(x) RISE=1 trailing",
        "AT=",
        "AT=1e999",
        "AT=0 AT=1",
        "AT=1 RISE=1",
        "AT=1 TD=1",
    ] {
        for query in [
            format!("TRIG {invalid} TARG AT=0"),
            format!("TRIG AT=0 TARG {invalid}"),
        ] {
            let line = format!(".MEAS TRAN bad {query}");
            assert!(
                matches!(Measurement::from_directive(&line), Err(SpicError::Parse(_))),
                "{line}"
            );
        }
    }
    for line in [
        ".MEAS AC bad TRIG AT=1 TARG AT=2",
        ".MEAS TRAN bad TRIG V(x) RISE=1",
        ".MEAS TRAN bad TARG V(x) FALL=1",
        ".MEAS TRAN bad TRIG AT=1 TARG AT=2 TARG AT=3",
    ] {
        assert!(Measurement::from_directive(line).is_err(), "{line}");
    }
}

#[test]
fn absent_events_and_unrepresentable_delays_fail_without_partial_results() {
    let (circuit, trace) = waveform();
    let mut evaluator = MeasureEvaluator::new();
    evaluator.add_measurement(Measurement::new_max("valid", "V(x)"));
    evaluator
        .evaluate_transient_with_circuit(&circuit, &trace)
        .unwrap();
    assert_eq!(evaluator.get_result("valid"), Some(1.));
    for query in [
        "TRIG V(x) RISE=3 TARG AT=0",
        "TRIG AT=0 TARG V(x) FALL=LAST TD=2",
        "TRIG V(x) VAL=2 CROSS=LAST TARG V(x) RISE=1",
        "TRIG V(missing) RISE=1 TARG AT=0",
        "TRIG AT=0 TARG V(x,missing) FALL=1",
        "TRIG AT=-1e308 TARG AT=1e308",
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
}
