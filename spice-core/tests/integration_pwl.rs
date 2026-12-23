use spice_core::{
    analysis::TransientAnalysis,
    circuit::elements::SourceWaveform,
    engine::{compute_transient_measurement_value, TransientMeasurementKind},
    parser::parse_netlist,
    solver::IntegrationMethod,
};

#[test]
fn initial_current_ramp_delivers_the_integral_of_the_drive() {
    let circuit = parse_netlist("I1 0 out PWL(0 0 1 1)\nC1 out 0 1\n").unwrap();
    // For C=1 F and i=t, v=t²/2. The first backward Euler step would
    // double the delivered charge if it consumed the entire ramp.
    let result = TransientAnalysis::new(1., 1.).run(&circuit).unwrap();
    assert_eq!(result.time_points.last(), Some(&1.));
    let actual = result.voltages.last().unwrap()[0];
    assert!((actual - 0.5).abs() <= 0.0005, "{actual}");
}

#[test]
fn starting_offset_is_not_spread_across_the_first_segment() {
    for source in ["V1 out 0 PWL(0 2 1 4)", "I1 0 out PWL(-1 0 1 4)"] {
        let circuit = parse_netlist(&format!("{source}\nR1 out 0 1\n")).unwrap();
        let result = TransientAnalysis::new(1., 1.).run(&circuit).unwrap();
        let values: Vec<_> = result.voltages.iter().map(|row| row[0]).collect();
        assert_eq!(values[0], 0.); // documented zero initial condition
        let mean = compute_transient_measurement_value(
            TransientMeasurementKind::Average,
            &result.time_points,
            &values,
        )
        .unwrap();
        assert!((mean - 3.).abs() < 0.002, "{source} {mean}");
    }
}

#[test]
fn repeated_knots_restart_without_integrating_the_old_current() {
    let circuit =
        parse_netlist("I1 0 out PWL(0 0 1 0 1 2 1.25 2 1.25 -1 3 -1)\nC1 out 0 1\n").unwrap();
    for method in [
        IntegrationMethod::Trapezoidal,
        IntegrationMethod::Gear,
        IntegrationMethod::BackwardEuler,
    ] {
        let mut analysis = TransientAnalysis::new(3., 1.).with_method(method);
        // Exercise the history restart even when a fixed timestep prevents
        // the adaptive controller from resolving the edge with smaller steps.
        analysis.timestep_controller.min_timestep = 1.;
        analysis.timestep_controller.max_timestep = 1.;
        let result = analysis.run_window(&circuit, 1., None).unwrap();
        assert_eq!(result.time_points, [1., 1.25, 2.25, 3.]);
        for (row, expected) in result.voltages.iter().zip([0., 0.5, -0.5, -1.25]) {
            assert!(
                (row[0] - expected).abs() < 1e-10,
                "{method:?} {} != {expected}",
                row[0]
            );
        }
    }
}

#[test]
fn duplicate_and_nonuniform_knots_preserve_their_one_sided_values() {
    let source = SourceWaveform::Pwl {
        points: vec![
            (-1e16, -1e16),
            (1., 1.),
            (1., 2.),
            (1., 3.),
            (1.25, 4.),
            (3., 4.),
        ],
    };
    assert_eq!(source.value_at(0.5), 0.5);
    assert_eq!(source.value_at(1.), 1.);
    assert_eq!(source.value_at(1.125), 3.5);
    assert_eq!(source.value_at(4.), 4.);
}

#[test]
fn delayed_small_ramp_across_an_rc_preserves_nonuniform_knots() {
    let circuit =
        parse_netlist("V1 in 0 PWL(0 0 1 0 2 1u 2.25 1u)\nR1 in out 1\nC1 out 0 1\n").unwrap();
    let trace = TransientAnalysis::new(2.25, 1.)
        .run_window(&circuit, 1., None)
        .unwrap();
    assert_eq!(trace.time_points[0], 1.);
    let end = trace.time_points.iter().position(|&t| t == 2.).unwrap();
    let out = circuit.get_node_index("out").unwrap() - 1;
    // For a unit time constant and a ramp of 1 µV/s, v(1s) = 1 µV/e.
    let expected = 1e-6 / std::f64::consts::E;
    let actual = trace.voltages[end][out];
    assert!(
        (actual / expected - 1.).abs() < 1e-3,
        "{actual} vs {expected}"
    );
}

#[test]
fn a_dense_smooth_ramp_does_not_need_additional_substeps() {
    use spice_core::circuit::{
        elements::{Capacitor, CurrentSource},
        Circuit,
    };
    let mut circuit = Circuit::new("dense ramp");
    let out = circuit.get_or_create_node("out");
    let mut drive = CurrentSource::new("I1", 0, out, 0.);
    let step = 1. / 1024.;
    drive.waveform = Some(SourceWaveform::Pwl {
        points: (0..=1024)
            .map(|i| {
                let time = f64::from(i) * step;
                (time, time * 1e-6)
            })
            .collect(),
    });
    circuit.add_element(Box::new(drive));
    circuit.add_element(Box::new(Capacitor::new("C1", out, 0, 1.)));
    let result = TransientAnalysis::new(1., step).run(&circuit).unwrap();
    // Only the first corners take a few short steps.
    let steps = result.time_points.len();
    assert!((1025..1050).contains(&steps), "{steps}");
    let end = result.voltages.last().unwrap()[0];
    assert!((end / 5e-7 - 1.).abs() < 1e-6, "{end}");
}

#[test]
fn programmatic_pwl_requires_a_finite_ordered_table() {
    use spice_core::circuit::{elements::VoltageSource, Circuit};
    for points in [
        vec![],
        vec![(0., f64::INFINITY)],
        vec![(f64::NAN, 1.)],
        vec![(2., 0.), (1., 1.)],
    ] {
        let mut circuit = Circuit::new("invalid ramp");
        let out = circuit.get_or_create_node("out");
        let mut drive = VoltageSource::new("Vramp", out, 0, 0.);
        drive.waveform = Some(SourceWaveform::Pwl { points });
        circuit.add_element(Box::new(drive));
        let error = TransientAnalysis::new(1., 1.).run(&circuit).unwrap_err();
        assert!(error.to_string().contains("Vramp"), "{error}");
    }
}
