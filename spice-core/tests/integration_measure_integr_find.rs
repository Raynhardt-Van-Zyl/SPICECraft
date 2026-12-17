use nalgebra::DVector;
use spice_core::{
    analysis::{MeasureEvaluator, MeasureType, Measurement, TransientResult},
    circuit::Circuit,
};

fn integral(name: &str, expr: &str) -> Measurement {
    Measurement {
        measure_type: MeasureType::Integr,
        ..Measurement::new_avg(name, expr)
    }
}

fn find(name: &str, expr: &str, at: f64) -> Measurement {
    Measurement {
        measure_type: MeasureType::FindAt {
            expr: expr.into(),
            at,
        },
        ..Measurement::new_avg(name, expr)
    }
}

fn trace(times: &[f64], voltages: &[f64]) -> TransientResult {
    TransientResult {
        time_points: times.to_vec(),
        voltages: voltages
            .iter()
            .map(|&v| DVector::from_element(1, v))
            .collect(),
    }
}

fn measure(measurement: Measurement, samples: &TransientResult) -> spice_core::Result<f64> {
    let mut circuit = Circuit::default();
    circuit.get_or_create_node("x");
    let mut evaluator = MeasureEvaluator::new();
    evaluator.add_measurement(measurement);
    let results = evaluator.evaluate_transient_with_circuit(&circuit, samples)?;
    Ok(results[0].value)
}

#[test]
fn differential_measurements_use_the_recorded_interval_and_adaptive_grid() {
    let mut circuit = Circuit::default();
    circuit.get_or_create_node("ref");
    circuit.get_or_create_node("out");
    // V(out,ref) ramps from 0 to 4 over 0.5 s, then to -2 over 2.5 s.
    // The two signed areas are 1 V s and 2.5 V s.
    let samples = TransientResult {
        time_points: vec![2., 2.125, 2.5, 5.],
        voltages: [[5., 5.], [1., 2.], [-2., 2.], [3., 1.]]
            .into_iter()
            .map(|row| DVector::from_row_slice(&row))
            .collect(),
    };
    let mut evaluator = MeasureEvaluator::new();
    for request in [
        integral("area", "V(out, ref)"),
        integral("opposite", "v(ref,out)"),
        find("start", "V(out,ref)", 2.),
        find("rising", "V(out,ref)", 2.25),
        find("peak", "V(out,ref)", 2.5),
        find("falling", "V(out,ref)", 4.375),
        find("end", "V(out,ref)", 5.),
    ] {
        evaluator.add_measurement(request);
    }
    let results = evaluator
        .evaluate_transient_with_circuit(&circuit, &samples)
        .unwrap();
    let actual: Vec<_> = results.iter().map(|m| m.value).collect();
    assert_eq!(actual, [3.5, -3.5, 0., 2., 4., -0.5, -2.]);

    // A failing request clears previously cached and partial results.
    evaluator.add_measurement(find("after", "out", 5.001));
    assert!(evaluator
        .evaluate_transient_with_circuit(&circuit, &samples)
        .is_err());
    assert!(evaluator.results.is_empty());
}

#[test]
fn single_sample_allows_only_exact_find_and_never_extrapolates() {
    let samples = trace(&[3.], &[123.]);
    assert_eq!(measure(find("exact", "x", 3.), &samples).unwrap(), 123.);
    assert!(measure(integral("area", "x"), &samples).is_err());
    for at in [2.999, 3.001, f64::INFINITY, f64::NEG_INFINITY, f64::NAN] {
        assert!(measure(find("bad", "x", at), &samples).is_err());
    }
    let mut evaluator = MeasureEvaluator::new();
    evaluator.add_measurement(integral("no_interval", "x"));
    evaluator.add_measurement(find("exact", "x", 3.));
    assert_eq!(evaluator.evaluate_transient(&samples).len(), 1);
    assert_eq!(evaluator.get_result("exact"), Some(123.));
}

#[test]
fn malformed_traces_fail_even_when_find_matches_a_valid_first_sample() {
    for samples in [
        trace(&[], &[]),
        trace(&[1., 2.], &[5.]),
        trace(&[1., 1.], &[5., 6.]),
        trace(&[1., 0.], &[5., 6.]),
        trace(&[1., f64::NAN], &[5., 6.]),
        trace(&[1., 2.], &[5., f64::INFINITY]),
    ] {
        assert!(measure(integral("area", "x"), &samples).is_err());
        assert!(measure(find("sample", "x", 1.), &samples).is_err());
    }
}

#[test]
fn compensated_area_and_interpolation_preserve_representable_extremes() {
    let area = |t: &[f64], v: &[f64]| measure(integral("area", "x"), &trace(t, v));
    let sample = |t: &[f64], v: &[f64], at| measure(find("sample", "x", at), &trace(t, v));
    assert_eq!(area(&[0., 1., 2.], &[1e300, 3., -1e300]).unwrap(), 3.);
    assert_eq!(area(&[0., 1e-200, 1e200], &[1., 0., 0.]).unwrap(), 5e-201);
    for v in [f64::from_bits(1), f64::MAX] {
        assert_eq!(area(&[0., 1.], &[v; 2]).unwrap(), v);
    }
    let extremes = [-f64::MAX, f64::MAX];
    assert_eq!(area(&extremes, &extremes).unwrap(), 0.);
    assert_eq!(sample(&extremes, &extremes, 0.).unwrap(), 0.);
    assert!(area(&[0., 2.], &[f64::MAX; 2]).is_err());
    let tiny = sample(&[0., 1e250], &[0., 1e250], 1e-250).unwrap();
    assert!((tiny / 1e-250 - 1.).abs() < 1e-13);
}
