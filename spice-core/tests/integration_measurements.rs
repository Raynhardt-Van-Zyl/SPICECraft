use nalgebra::DVector;
use spice_core::analysis::{MeasureEvaluator, Measurement, TransientResult};
use spice_core::circuit::Circuit;
use spice_core::engine::{
    compute_measurement_value as samples, compute_transient_measurement_value as waveform,
    transient_node_trace, AnalysisRequest, RunOutput, SimulationSession,
    TransientMeasurementKind::{Average, Max, Min, PeakToPeak, Rms},
    TransientMeasurementRequest,
};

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
    assert!(evaluator.evaluate_transient(&result).is_empty());
    evaluator
        .evaluate_transient_with_circuit(&circuit, &result)
        .unwrap();
    assert_eq!(evaluator.get_result("ref"), Some(5.));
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
