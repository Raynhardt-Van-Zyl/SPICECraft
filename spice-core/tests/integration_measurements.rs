use nalgebra::DVector;
use spice_core::analysis::{
    ACAnalysis, ACSweepMode, MeasureEvaluator, MeasureType, Measurement, TransientResult,
};
use spice_core::circuit::Circuit;
use spice_core::engine::{
    compute_measurement_value as samples, compute_transient_measurement_value as waveform,
    transient_node_trace, AnalysisRequest, RunOutput, SimulationSession,
    TransientMeasurementKind::{Average, Max, Min, PeakToPeak, Rms},
    TransientMeasurementRequest,
};
use spice_core::parser::parse_netlist;
use std::f64::consts::TAU;

fn close(actual: f64, expected: f64) {
    assert!(
        (actual / expected - 1.0).abs() < 1e-13,
        "{actual:e} != {expected:e}"
    );
}

#[test]
fn analytic_ramp_and_plateau_do_not_depend_on_step_density() {
    // Ramp from 0 to 2 for one second, followed by three seconds at 2.
    // Integral = 1 + 6, integral of the square = 4/3 + 12.
    for (times, values) in [
        (vec![2., 3., 6.], vec![0., 2., 2.]),
        (
            vec![2., 2.1, 2.5, 3., 5.9, 6.],
            vec![0., 0.2, 1., 2., 2., 2.],
        ),
    ] {
        close(waveform(Average, &times, &values).unwrap(), 1.75);
        close(
            waveform(Rms, &times, &values).unwrap(),
            (10.0_f64 / 3.0).sqrt(),
        );
        assert_eq!(waveform(Min, &times, &values).unwrap(), 0.0);
        assert_eq!(waveform(Max, &times, &values).unwrap(), 2.0);
        assert_eq!(waveform(PeakToPeak, &times, &values).unwrap(), 2.0);
    }
    close(samples(Average, &[0., 2., 2.]).unwrap(), 4.0 / 3.0);
    close(samples(Rms, &[0., 2., 2.]).unwrap(), (8.0_f64 / 3.0).sqrt());
}

#[test]
fn signed_ramps_and_extreme_finite_samples_are_stable() {
    let times = [-f64::MAX, f64::MAX];
    for peak in [1e-300, 1., 1e300, f64::MAX] {
        let values = [-peak, peak];
        assert_eq!(waveform(Average, &times, &values).unwrap(), 0.0);
        close(
            waveform(Rms, &times, &values).unwrap(),
            peak / 3.0_f64.sqrt(),
        );
        close(samples(Rms, &values).unwrap(), peak);
        close(samples(Average, &[peak, peak, -peak]).unwrap(), peak / 3.);
    }
    let times = [0., 1e-300, 1e300];
    let pulse = [1e300, 0., 0.];
    close(waveform(Average, &times, &pulse).unwrap(), 5e-301);
    close(waveform(Rms, &times, &pulse).unwrap(), 1. / 3.0_f64.sqrt());
    let cancelling = [1e300, 3.0, -1e300];
    close(samples(Average, &cancelling).unwrap(), 1.0);
    close(waveform(Average, &[0., 1., 2.], &cancelling).unwrap(), 1.5);
}

#[test]
fn invalid_data_is_rejected_instead_of_returning_nonfinite_values() {
    for kind in [Average, Rms, PeakToPeak, Max, Min] {
        assert!(samples(kind, &[]).is_err());
        assert!(samples(kind, &[1., f64::INFINITY]).is_err());
        assert!(waveform(kind, &[0., 1.], &[0., f64::NAN]).is_err());
        assert!(waveform(kind, &[0., 1.], &[0.]).is_err());
        for times in [[0., 0.], [1., 0.], [0., f64::NAN], [0., f64::INFINITY]] {
            assert!(waveform(kind, &times, &[0., 1.]).is_err());
        }
    }
    assert!(waveform(Average, &[0.], &[1.]).is_err());
    assert!(waveform(Rms, &[0.], &[1.]).is_err());
    assert_eq!(waveform(Max, &[0.], &[1.]).unwrap(), 1.);
    assert!(samples(PeakToPeak, &[-f64::MAX, f64::MAX]).is_err());
}

#[test]
fn session_measures_adaptive_waveforms_on_the_requested_node() {
    let mut session = SimulationSession::from_netlist(
        "* Ramp and voltage divider\nV1 in 0 PWL(0 0 1 2 4 2)\nR1 in out 1k\nR2 out 0 1k\n.END\n",
    )
    .unwrap();
    let output = session
        .run(AnalysisRequest::TransientMeasurements {
            time_step: 0.07,
            stop_time: 4.,
            measurements: vec![
                TransientMeasurementRequest {
                    name: "input".into(),
                    kind: Average,
                    node: "in".into(),
                },
                TransientMeasurementRequest {
                    name: "output".into(),
                    kind: Rms,
                    node: "out".into(),
                },
            ],
        })
        .unwrap();
    let RunOutput::TransientMeasurements { results, .. } = output else {
        panic!("unexpected output")
    };
    close(results[0].value, 1.75);
    // The solver's gmin slightly loads the divider.
    assert!((results[1].value - (10.0_f64 / 3.0).sqrt() / 2.).abs() < 1e-8);
}

#[test]
fn evaluator_resolves_named_nodes_and_reports_missing_samples() {
    let mut circuit = Circuit::default();
    circuit.get_or_create_node("in");
    circuit.get_or_create_node("out");
    let mut result = TransientResult {
        time_points: vec![0., 1., 4.],
        voltages: vec![
            DVector::from_vec(vec![5., 0.]),
            DVector::from_vec(vec![5., 2.]),
            DVector::from_vec(vec![5., 2.]),
        ],
    };
    let mut evaluator = MeasureEvaluator::new();
    evaluator.add_measurement(Measurement::new_avg("ref", "in"));
    evaluator.add_measurement(Measurement::new_rms("rms", "v(out)"));
    evaluator.add_measurement(Measurement::new_avg("difference", "V(out, in)"));
    evaluator.add_measurement(Measurement::new_max("inverted", "V(0, out)"));
    assert!(evaluator.evaluate_transient(&result).is_empty());
    evaluator
        .evaluate_transient_with_circuit(&circuit, &result)
        .unwrap();
    assert_eq!(evaluator.get_result("ref"), Some(5.));
    assert_eq!(evaluator.get_result("difference"), Some(-3.25));
    assert_eq!(evaluator.get_result("inverted"), Some(0.));
    close(
        evaluator.get_result("rms").unwrap(),
        (10.0_f64 / 3.0).sqrt(),
    );
    assert!(transient_node_trace(&circuit, &result.voltages, "missing").is_err());
    result.voltages[1] = DVector::from_vec(vec![5.]);
    assert!(transient_node_trace(&circuit, &result.voltages, "out").is_err());
    assert!(evaluator
        .evaluate_transient_with_circuit(&circuit, &result)
        .is_err());
    assert!(evaluator.results.is_empty());
}

#[test]
fn ac_extrema_use_the_requested_nodes_and_complex_voltage_difference() {
    let circuit = parse_netlist("V1 in 0 AC 1\nR1 in out 1\nC1 out 0 1\n").unwrap();
    let sweep = ACAnalysis::new(1.0 / TAU, 2.0 / TAU, 2)
        .run(&circuit)
        .unwrap();
    let mut evaluator = MeasureEvaluator::new();
    evaluator.add_measurement(Measurement::new_ac_min("out_min", "out"));
    evaluator.add_measurement(Measurement::new_ac_max("out_max", "V(out)"));
    evaluator.add_measurement(Measurement::new_ac_min("drop_min", "v( in , out )"));
    evaluator.add_measurement(Measurement::new_ac_max("drop_max", "V(out,in)"));
    evaluator.add_measurement(Measurement::new_ac_min("input", "V(0,in)"));
    evaluator.add_measurement(Measurement::new_ac_max("ground", "V(0)"));
    evaluator.add_measurement(Measurement::new_avg("tran_only", "V(out)"));
    assert!(evaluator.evaluate_ac(&sweep).is_empty());
    let measurements = evaluator
        .evaluate_ac_with_circuit(&circuit, &sweep)
        .unwrap();
    assert_eq!(measurements.len(), 6);
    assert!(matches!(measurements[0].measure_type, MeasureType::Min));
    assert!(matches!(measurements[1].measure_type, MeasureType::Max));
    assert!(evaluator.get_result("tran_only").is_none());

    // Vout = 1/(1+jω), Vdrop = jω/(1+jω), apart from the 1 pS shunt.
    for (name, expected) in [
        ("out_min", 1. / 5.0_f64.sqrt()),
        ("out_max", 1. / 2.0_f64.sqrt()),
        ("drop_min", 1. / 2.0_f64.sqrt()),
        ("drop_max", 2. / 5.0_f64.sqrt()),
        ("input", 1.),
        ("ground", 0.),
    ] {
        let actual = evaluator.get_result(name).unwrap();
        assert!(
            (actual - expected).abs() < 1e-11,
            "{name} {actual} != {expected}"
        );
    }
}

#[test]
fn ac_rejects_unknown_or_malformed_requests_without_partial_results() {
    let circuit = parse_netlist("V1 in 0 AC 2\nR1 in out 10\nR2 out 0 10\n").unwrap();
    let sweep = ACAnalysis::new(100., 100., 1).run(&circuit).unwrap();
    let mut evaluator = MeasureEvaluator::new();
    evaluator.add_measurement(Measurement::new_ac_max("ok", "V(in)"));
    evaluator
        .evaluate_ac_with_circuit(&circuit, &sweep)
        .unwrap();
    assert_eq!(evaluator.get_result("ok"), Some(2.));
    for expr in [
        "",
        "missing",
        "V(in,unknown)",
        "V(out,)",
        "V(,in)",
        "V(in,0,out)",
        "V(in)+V(out)",
        "I(R1)",
        "IM()",
        "IR(V1,V1)",
        "Imag(V1)",
        "V(in",
        "in,out",
        "V()",
        "V(out))",
    ] {
        evaluator.add_measurement(Measurement::new_ac_min("bad", expr));
        assert!(
            evaluator
                .evaluate_ac_with_circuit(&circuit, &sweep)
                .is_err(),
            "{expr}"
        );
        assert!(evaluator.results.is_empty());
        evaluator.measurements.pop();
    }
    let mut unsupported = Measurement::new_ac_max("bad", "out");
    unsupported.measure_type = MeasureType::Sum;
    evaluator.add_measurement(unsupported);
    assert!(evaluator
        .evaluate_ac_with_circuit(&circuit, &sweep)
        .is_err());
    assert!(evaluator.results.is_empty());
}

#[test]
fn ac_single_signal_wrapper_and_invalid_data_are_safe() {
    let circuit = parse_netlist("V1 out 0 AC 2 90\nR1 out 0 1\n").unwrap();
    let mut sweep = ACAnalysis::new(0., 100., 2)
        .with_sweep_mode(ACSweepMode::Linear)
        .run(&circuit)
        .unwrap();
    let mut evaluator = MeasureEvaluator::new();
    evaluator.add_measurement(Measurement::new_ac_max("peak", "V(out)"));
    assert!(evaluator.evaluate_ac(&[]).is_empty());
    assert!(evaluator.evaluate_ac_with_circuit(&circuit, &[]).is_err());
    assert_eq!(evaluator.evaluate_ac(&sweep)[0].value, 2.);
    evaluator.add_measurement(Measurement::new_ac_min("ambiguous", "V(out,ref)"));
    assert_eq!(evaluator.evaluate_ac(&sweep).len(), 1);
    evaluator.measurements.pop();

    for invalid in [f64::NAN, f64::INFINITY, -1.] {
        sweep[1].frequency = invalid;
        assert!(evaluator
            .evaluate_ac_with_circuit(&circuit, &sweep)
            .is_err());
    }
    sweep[1].frequency = 100.;
    sweep[1].voltages[0].im = f64::NAN;
    assert!(evaluator
        .evaluate_ac_with_circuit(&circuit, &sweep)
        .is_err());
    assert!(evaluator.evaluate_ac(&sweep).is_empty());
    sweep[1].voltages = DVector::zeros(0);
    assert!(evaluator
        .evaluate_ac_with_circuit(&circuit, &sweep)
        .is_err());
    assert!(evaluator.evaluate_ac(&sweep).is_empty());
}
