use nalgebra::DVector;
use spice_core::{
    analysis::{
        measure::WindowStatistic, MeasureEvaluator, MeasureType, Measurement, TransientResult,
    },
    circuit::Circuit,
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    parser::parse_prepared_netlist,
    SpicError,
};

fn trace(times: &[f64], values: &[f64]) -> TransientResult {
    TransientResult {
        time_points: times.to_vec(),
        voltages: values
            .iter()
            .map(|&v| DVector::from_element(1, v))
            .collect(),
    }
}

fn check(trace: &TransientResult, statistic: &str, bounds: &str, expected: f64) {
    let line = format!(".MEAS TRAN result {statistic} V(x) {bounds}");
    let mut evaluator = MeasureEvaluator::new();
    evaluator.add_measurement(Measurement::from_directive(&line).unwrap());
    let results = evaluator.evaluate_transient(trace);
    assert_eq!(results.len(), 1, "{line}");
    let actual = results[0].value;
    assert!(
        (actual - expected).abs() <= expected.abs() * 1e-13,
        "{line} gave {actual}, expected {expected}"
    );
}

#[test]
fn both_interpolated_endpoints_and_every_interior_knot_contribute() {
    // Restricting to [3,6.5] gives a 0 -> 4 ramp over 2 s, then 4 -> -2
    // over 1.5 s. The integrals of v and v² are 11/2 and 50/3.
    for data in [
        trace(&[1., 2., 5., 7., 9.], &[-10., -2., 4., -4., 10.]),
        trace(
            &[2., 3., 3.25, 5., 6., 6.5, 7.],
            &[-2., 0., 0.5, 4., 0., -2., -4.],
        ),
    ] {
        for (statistic, expected) in [
            ("MAX", 4.),
            ("MIN", -2.),
            ("PP", 6.),
            ("AVG", 11. / 7.),
            ("RMS", (100.0_f64 / 21.).sqrt()),
            ("INTEG", 5.5),
        ] {
            check(&data, statistic, "TO=6.5 FROM=3", expected);
        }
    }
}

#[test]
fn a_window_can_lie_strictly_inside_one_segment() {
    let data = trace(&[2., 5.], &[-2., 4.]);
    for (statistic, expected) in [
        ("MIN", -1.5),
        ("MAX", 1.),
        ("PP", 2.5),
        ("AVG", -0.25),
        ("INTEG", -0.3125),
    ] {
        check(&data, statistic, "FROM=2.25 TO=3.5", expected);
    }
    // An ordinary fractional offset underflows here, but v(t)=t.
    let huge = trace(&[0., 1e300], &[0., 1e300]);
    check(&huge, "AVG", "FROM=1e-300 TO=3e-300", 2e-300);
    let bipolar = trace(&[0., 4.], &[-f64::MAX, f64::MAX]);
    check(&bipolar, "MAX", "FROM=1 TO=3", f64::MAX * 0.5);
}

#[test]
fn inferred_one_sided_windows_use_absolute_retained_limits_and_signed_probes() {
    let deck = ".TITLE retained interval
V1 sig 0 PWL(0 0 10u 10)
V2 ref 0 1
.TRAN 2u 10u 2u
.MEAS TRAN early AVG V(sig,ref) TO=3.5u
.MEAS TRAN late AVG V(sig,ref) FROM=7.25u
.measure tran area INTEG v ( ref , sig ) FroM = 2250ns tO= 7.75us ; comment
.MEAS TRAN full AVG V(sig,ref) FROM=2u TO=10u
.END";
    let prepared = parse_prepared_netlist(deck).unwrap().without_source_text();
    let mut session = SimulationSession::from_prepared(prepared).unwrap();
    let RunOutput::Measurements { results, .. } = session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected measurement report");
    };
    assert_eq!(results.len(), 4);
    for (result, expected) in results.iter().zip([1.75, 7.625, -22e-6, 5.]) {
        assert!((result.value - expected).abs() < 1e-12, "{result:?}");
    }
    let MeasureType::Window {
        statistic: WindowStatistic::Integral,
        from,
        to,
    } = results[2].measure_type
    else {
        panic!("expected bounded integral");
    };
    assert_eq!((from, to), (Some(2.25e-6), Some(7.75e-6)));
}

#[test]
fn malformed_bounds_and_unsupported_operations_are_parse_errors() {
    for options in [
        " FROM",
        " FROM=",
        " FROM = TO=2",
        "FROM=1",
        " FROM==2",
        " FROM=1 TO=0",
        " FROM=1 TO=1",
        " TO=0",
        " TO=-1",
        " FROM=-1p",
        " FROM=NaN",
        " TO=inf",
        " TO=1e-999",
        " FROM=1e309",
        " FROM={x}",
        " TO=2 + 3",
        " FROM=1 TO=2 extra",
        " FROM=1 from=2",
        " TO=3 TO=4",
        " FROM=1 TO=2 TD=1",
    ] {
        let line = format!(".MEAS TRAN m MAX V(x){options}");
        assert!(
            matches!(Measurement::from_directive(&line), Err(SpicError::Parse(_))),
            "{line}"
        );
    }
    for operation in [
        "AC m FIND VM(x) AT=1",
        "AC m WHEN VR(x)=1",
        "TRAN m FIND V(x) AT=1",
        "TRAN m FIND V(y) WHEN V(x)=1",
        "TRAN m WHEN V(x)=1",
        "TRAN m TRIG AT=0 TARG V(x) RISE=1",
    ] {
        let line = format!(".MEAS {operation} FROM=1 TO=2");
        assert!(Measurement::from_directive(&line).is_err(), "{line}");
    }
}

#[test]
fn bounds_cannot_extrapolate_or_reduce_a_window_to_one_point() {
    let mut circuit = Circuit::default();
    circuit.get_or_create_node("x");
    let data = trace(&[2., 3., 6.], &[0., 1., 3.]);
    let mut evaluator = MeasureEvaluator::new();
    evaluator.add_measurement(Measurement::new_max("peak", "x"));
    for (from, to) in [
        (Some(1.), None),
        (None, Some(7.)),
        (Some(6.), None),
        (None, Some(2.)),
        (Some(5.), Some(4.)),
        (Some(f64::NAN), None),
        (None, Some(f64::INFINITY)),
    ] {
        let mut invalid = Measurement::new_min("bad", "x");
        invalid.measure_type = MeasureType::Window {
            statistic: WindowStatistic::Min,
            from,
            to,
        };
        evaluator.add_measurement(invalid);
        assert!(
            matches!(
                evaluator.evaluate_transient_with_circuit(&circuit, &data),
                Err(SpicError::Analysis(_))
            ),
            "{from:?} {to:?}"
        );
        assert!(evaluator.results.is_empty());
        evaluator.measurements.pop();
    }
}

#[test]
fn hidden_startup_samples_are_unavailable_to_measurements() {
    let mut session = SimulationSession::from_netlist(
        "V1 x 0 1\n.TRAN 2u 10u 2u\n.MEAS TRAN startup INTEG V(x) FROM=1u TO=5u\n.END",
    )
    .unwrap();
    let error = session.run(AnalysisRequest::Infer).unwrap_err();
    assert!(
        matches!(&error, SpicError::Analysis(message) if message.contains("recorded interval")),
        "{error}"
    );
}
