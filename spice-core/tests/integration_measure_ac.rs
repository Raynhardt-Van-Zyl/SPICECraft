use nalgebra::DVector;
use num_complex::Complex64;
use spice_core::{
    analysis::{measure::AnalysisKind, ACResult, MeasureEvaluator, MeasureResult, Measurement},
    circuit::Circuit,
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    parser::parse_prepared_netlist,
};
use std::f64::consts::TAU;

fn check(results: &[MeasureResult], expected: &[(&str, f64)]) {
    assert_eq!(results.len(), expected.len());
    for (result, &(name, value)) in results.iter().zip(expected) {
        assert_eq!(result.name, name);
        assert!(
            (result.value - value).abs() < 5e-10 * value.abs().max(1.),
            "{name} gave {}, expected {value}",
            result.value
        );
    }
}

#[test]
fn inferred_report_projects_the_complex_difference_in_both_polarities() {
    let deck = "Va a 0 AC 3\nVb b 0 AC 4 90\n.AC LIN 3 1k 3k\n\
        .MEAS AC mag FIND V(a,b) AT=1k\n\
        .MEAS AC reverse MIN VM(b,a)\n\
        .measure ac dB FIND vDb ( a , b ) AT = 1.5k\n\
        .MEAS AC real AVG VR(a,b)\n\
        .MEAS AC imag MAX VI(a,b)\n\
        .MEAS AC phase FIND VP(a,b) AT=2k\n\
        .MEAS AC flipped FIND VP(b,a) AT=3k\n\
        .MEAS AC ground INTEG VI(0,b) FROM=1.25k TO=2.75k\n";
    let prepared = parse_prepared_netlist(deck).unwrap().without_source_text();
    let mut session = SimulationSession::from_prepared(prepared).unwrap();
    let RunOutput::Measurements { analysis, results } =
        session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected AC measurements")
    };
    assert_eq!(analysis, AnalysisKind::Ac);
    check(
        &results,
        &[
            ("mag", 5.),
            ("reverse", 5.),
            ("dB", 20. * 5_f64.log10()),
            ("real", 3.),
            ("imag", -4.),
            ("phase", (-4_f64).atan2(3.)),
            ("flipped", 4_f64.atan2(-3.)),
            ("ground", -6000.),
        ],
    );
    let plot = AnalysisRequest::infer_from_specs(session.analyses());
    assert!(matches!(session.run(plot).unwrap(), RunOutput::Ac { .. }));
}

#[test]
fn logarithmic_rc_sweep_interpolates_projected_values_linearly_in_hertz() {
    // H = 1/(1+j f/10). At 10 and 100 Hz the real components are 1/2 and
    // 1/101. FIND WHEN uses the same segment fraction for the dB trace.
    let deck = "Vin in 0 AC 1\nR1 in out 1\nC1 out 0 0.015915494309189534\n\
        .AC DEC 1 1 100\n\
        .MEAS AC midpoint FIND V(out) AT=55\n\
        .MEAS AC crossing WHEN VR(out)=0.25 FALL=1\n\
        .MEAS AC decibels FIND VDB(out) WHEN VR(out)=250m CROSS=LAST\n\
        .MEAS AC drop FIND VM(in,out) WHEN VR(in,out)=0.75 RISE=1\n";
    let mut session = SimulationSession::from_netlist(deck).unwrap();
    let RunOutput::Measurements { results, .. } = session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected AC measurements")
    };
    let fraction = 0.25 / (0.5 - 1. / 101.);
    let interpolate = |a: f64, b: f64| a + fraction * (b - a);
    check(
        &results,
        &[
            (
                "midpoint",
                (2_f64.sqrt().recip() + 101_f64.sqrt().recip()) / 2.,
            ),
            ("crossing", interpolate(10., 100.)),
            (
                "decibels",
                interpolate(-10. * 2_f64.log10(), -10. * 101_f64.log10()),
            ),
            (
                "drop",
                interpolate(2_f64.sqrt().recip(), 10. / 101_f64.sqrt()),
            ),
        ],
    );
}

fn sweep(samples: &[(f64, f64, f64)]) -> Vec<ACResult> {
    samples
        .iter()
        .map(|&(frequency, re, im)| ACResult {
            frequency,
            omega: TAU * frequency,
            voltages: DVector::from_element(1, Complex64::new(re, im)),
            branch_currents: Default::default(),
        })
        .collect()
}

fn evaluator(lines: &[&str]) -> MeasureEvaluator {
    let mut evaluator = MeasureEvaluator::new();
    for line in lines {
        evaluator
            .add_measurement(Measurement::from_directive(&format!(".MEAS AC {line}")).unwrap());
    }
    evaluator
}

#[test]
fn frequency_weighted_statistics_include_interpolated_bounds_and_interior_knots() {
    let points = sweep(&[(1., -2., 1.), (10., 4., 1.), (100., -2., 1.)]);
    // The clipped trace rises from 0 to 4 over 6 Hz and falls to -1 over
    // 75 Hz. Its signed area is 124.5 and its squared area is 357.
    let mut evaluator = evaluator(&[
        "min MIN VR(x) FROM=4 TO=85",
        "max MAX VR(x) FROM=4 TO=85",
        "pp PP VR(x) FROM=4 TO=85",
        "avg AVG VR(x) FROM=4 TO=85",
        "rms RMS VR(x) FROM=4 TO=85",
        "integral INTEG VR(x) TO=85 FROM=4",
        "early AVG VR(x) TO=4",
        "late INTEG VR(x) FROM=4",
        "full_pp PP VR(x)",
        "full_avg AVG VR(x)",
        "full_rms RMS VR(x)",
        "full_area INTEG VR(x)",
    ]);
    check(
        &evaluator.evaluate_ac(&points),
        &[
            ("min", -1.),
            ("max", 4.),
            ("pp", 5.),
            ("avg", 124.5 / 81.),
            ("rms", (357_f64 / 81.).sqrt()),
            ("integral", 124.5),
            ("early", -1.),
            ("late", 102.),
            ("full_pp", 6.),
            ("full_avg", 1.),
            ("full_rms", 2.),
            ("full_area", 99.),
        ],
    );
}

#[test]
fn crossing_counts_and_last_select_on_frequency_and_sample_the_other_projection() {
    let points = sweep(&[
        (1., -2., 4.),
        (10., 4., 0.),
        (100., -2., -2.),
        (1000., 4., 8.),
    ]);
    let mut evaluator = evaluator(&[
        "first WHEN VR(x)=1",
        "second WHEN VR(x)=1 CROSS=2",
        "last WHEN VR(x)=1 RISE=2",
        "fall FIND VI(x) WHEN VR(x)=1 FALL=LAST",
        "value FIND VI(x) WHEN VR(x)=1 CROSS=LAST",
    ]);
    check(
        &evaluator.evaluate_ac(&points),
        &[
            ("first", 5.5),
            ("second", 55.),
            ("last", 550.),
            ("fall", -1.),
            ("value", 3.),
        ],
    );
}

#[test]
fn principal_phase_is_in_radians_and_is_not_unwrapped_across_the_branch_cut() {
    let points = sweep(&[(10., -1., 1.), (100., -1., -1.)]);
    let mut evaluator = evaluator(&[
        "span PP VP(x)",
        "middle FIND VP(x) AT=55",
        "edge WHEN VP(x)=0 FALL=1",
    ]);
    check(
        &evaluator.evaluate_ac(&points),
        &[("span", 0.75 * TAU), ("middle", 0.), ("edge", 55.)],
    );
}

#[test]
fn exact_zero_hertz_find_and_extrema_preserve_small_and_large_finite_magnitudes() {
    let mut evaluator = evaluator(&["here FIND VDB(x) AT=0", "level MAX VDB(x)", "span PP VM(x)"]);
    for (magnitude, db) in [(1e-300, -6000.), (1e300, 6000.)] {
        let points = sweep(&[(0., 0., magnitude)]);
        check(
            &evaluator.evaluate_ac(&points),
            &[("here", db), ("level", db), ("span", 0.)],
        );
    }
}

#[test]
fn invalid_projections_and_missing_frequencies_clear_the_whole_report() {
    let mut circuit = Circuit::default();
    circuit.get_or_create_node("x");
    let points = sweep(&[(1., 1., 0.), (2., 0., 1.)]);
    let mut evaluator = evaluator(&["ok MAX VM(x,x)"]);
    for invalid in [
        "MAX VDB(x,x)",
        "FIND VP(0) AT=2",
        "WHEN VP(x,x)=0",
        "FIND VDB(0) WHEN VR(x)=0.5",
        "MAX VM(missing)",
        "FIND VR(x) AT=0.5",
        "FIND VR(x) AT=2.5",
        "AVG VM(x) FROM=0.5",
        "INTEG VI(x) TO=3",
        "MIN VR(x) FROM=2",
        "WHEN VR(x)=0.5 RISE=1",
        "WHEN VR(x)=0.5 CROSS=2",
    ] {
        evaluator
            .evaluate_ac_with_circuit(&circuit, &points)
            .unwrap();
        assert_eq!(evaluator.get_result("ok"), Some(0.));
        evaluator.add_measurement(
            Measurement::from_directive(&format!(".MEAS AC bad {invalid}")).unwrap(),
        );
        assert!(
            evaluator
                .evaluate_ac_with_circuit(&circuit, &points)
                .is_err(),
            "{invalid}"
        );
        assert!(evaluator.results.is_empty());
        evaluator.measurements.pop();
    }
}

#[test]
fn manual_ac_requests_cannot_apply_transient_delay_or_trigger_options() {
    let mut circuit = Circuit::default();
    circuit.get_or_create_node("x");
    let points = sweep(&[(1., 0., 0.), (2., 1., 0.)]);
    for query in [
        "WHEN V(x)=0.5 TD=0",
        "FIND V(x) WHEN V(x)=0.5 TD=1",
        "TRIG AT=1 TARG AT=2",
    ] {
        let mut request = Measurement::from_directive(&format!(".MEAS TRAN bad {query}")).unwrap();
        request.analysis_type = AnalysisKind::Ac;
        let mut evaluator = evaluator(&["ok MAX V(x)"]);
        evaluator.add_measurement(request);
        assert!(
            evaluator
                .evaluate_ac_with_circuit(&circuit, &points)
                .is_err(),
            "{query}"
        );
        assert!(evaluator.results.is_empty());
    }
}

#[test]
fn frequency_axis_must_increase_and_have_span_for_average_rms_and_area() {
    let mut circuit = Circuit::default();
    circuit.get_or_create_node("x");
    for statistic in ["AVG", "RMS", "INTEG"] {
        let mut evaluator = evaluator(&[&format!("bad {statistic} VM(x)")]);
        for points in [
            sweep(&[(1., 1., 0.)]),
            sweep(&[(1., 1., 0.), (1., 2., 0.)]),
            sweep(&[(2., 1., 0.), (1., 2., 0.)]),
        ] {
            assert!(
                evaluator
                    .evaluate_ac_with_circuit(&circuit, &points)
                    .is_err(),
                "{statistic}"
            );
        }
    }
}

#[test]
fn programmatic_find_when_projects_each_operand_independently() {
    use spice_core::analysis::measure::Edge;
    let points = sweep(&[(10., 3., 1.), (100., 1., 7.)]);
    let mut query = Measurement::new_find_when("sample", "VI(x)", "VR(x)=2.5", Edge::Falling);
    query.analysis_type = AnalysisKind::Ac;
    let mut evaluator = MeasureEvaluator::new();
    evaluator.add_measurement(query);
    check(&evaluator.evaluate_ac(&points), &[("sample", 2.5)]);
}
