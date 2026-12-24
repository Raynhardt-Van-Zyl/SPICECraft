use spice_core::{
    analysis::TransientAnalysis,
    circuit::elements::SourceWaveform,
    engine::{compute_transient_measurement_value, SimulationSession, TransientMeasurementKind},
    parser::{netlist_warnings, parse_netlist},
    solver::IntegrationMethod,
};

#[test]
fn strict_import_asks_for_the_points_in_order_of_time() {
    // ngspice 44.2 warns and follows the order of the card. The parser sorts.
    let deck = |card: &str| format!("* t\n.param t=1u\n{card}\nR1 a 0 1k\n.tran 1u 3u\n");
    for (card, time, before) in [
        ("V1 a 0 PWL(0 0 2u 2 1u 1 3u 0)", "1u", "2u"),
        ("I1 0 a DC 1 AC 1 pwl (0, 0, 2u, 2, {t}, 1)", "{t}", "2u"),
        ("V1 a 0 PWL(0 0 {2 * t} 2 1.9u 1)", "1.9u", "{2 * t}"),
        ("V1 a 0 PWL(1u 0 1u 1 -2u 1)", "-2u", "1u"),
        (
            "X1 a c\n.subckt c p\nV1 p 0 PWL(2u 0 1u 1)\n.ends",
            "1u",
            "2u",
        ),
        // The value of `d` belongs to the caller. Two calls give one warning.
        (
            "X1 a c d=1u\nX2 a c d=.5u\n.subckt c p d=3u\nV1 p 0 PWL(2u 0 {d} 1)\n.ends",
            "{d}",
            "2u",
        ),
        (
            "X1 a c d=1u\n.subckt c p d=0 e=2u\nI1 p 0 PWL(0 0 {e} 1 {d} 5 4u 5)\n.ends",
            "{d}",
            "{e}",
        ),
        // Only the definition declares `d`, so the card waits for the instance.
        (
            "X1 a c\n.subckt c p\n.param d=9u\nV1 p 0 PWL(2u 0 1u 1 {d} 1)\n.ends",
            "1u",
            "2u",
        ),
        (
            "X1 a c q=1u\n.subckt c p q=3u\nv1 p 0 pwl(0 0 2u 1 {q} 2)\n.ends",
            "{q}",
            "2u",
        ),
        // The card does not use the parameter, so the instance adds nothing.
        (
            "X1 a c q=1u\n.subckt c p q=3u\nV1 p 0 PWL(2u 0 1u 1)\nR2 p 0 {q*1e9}\n.ends",
            "1u",
            "2u",
        ),
    ] {
        let deck = deck(card);
        let line = 3 + card
            .lines()
            .position(|line| line.to_uppercase().contains("PWL"))
            .unwrap();
        let message = format!("the PWL time '{time}' is before '{before}', sort the points");
        let error = SimulationSession::from_netlist_strict(&deck, "t.cir").err();
        let error = error.expect(card).to_string();
        assert!(error.contains(&format!("t.cir:{line}: ")), "{error}");
        assert!(error.contains(&message), "{error}");
        SimulationSession::from_netlist(&deck).unwrap();
        let warnings = netlist_warnings(&deck, "t.cir");
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].contains(&message), "{warnings:?}");
    }
    for card in [
        // Two points at one time are a jump.
        "V1 a 0 PWL(0 0 1u 1 1u 5 2u 5)",
        "V1 a 0 PWL(-1u 3 0 2 {t} 1)",
        // Only the values decrease.
        "V1 a 0 PWL(0 3 1u 2 2u 1)",
        // The global `t` hides behind the parameter of the definition.
        "X1 a c\n.subckt c p t=3u\nV1 p 0 PWL(2u 0 {t} 1)\n.ends",
        // The call corrects the default.
        "X1 a c d=3u\n.subckt c p d=0\nV1 p 0 PWL(2u 0 {d} 1)\n.ends",
    ] {
        SimulationSession::from_netlist_strict(&deck(card), "t").expect(card);
    }
}

#[test]
fn a_time_without_a_value_does_not_hide_later_ones() {
    // Nothing calls the definition, so `nope` never gets a value.
    let deck = "* t\nR1 a 0 1k\n.subckt c p\nV1 p 0 PWL(2u 0 {nope} 1 1u 1)\n.ends\n.op\n";
    let error = SimulationSession::from_netlist_strict(deck, "t").err();
    let error = error.unwrap().to_string();
    assert!(error.contains("'1u' is before '2u'"), "{error}");
}

#[test]
fn each_card_of_a_nested_instance_is_named_once() {
    let deck = "* t\nX1 a c\nX2 a c\n.subckt c p\nXin p d t=1u\n.ends\n.subckt d p t=3u\n\
         V1 p x PWL(0 0 2u 1 {t} 2)\nV2 x 0 PWL(0 0 2u 1 {t} 2)\n.ends\nR1 a 0 1k\n.tran 1u 5u\n";
    let warnings = netlist_warnings(deck, "t.cir");
    assert_eq!(warnings.len(), 2, "{warnings:?}");
    for (warning, source) in warnings.iter().zip(["V1", "V2"]) {
        let place = format!("(instance X1.Xin.{source})");
        assert!(warning.contains(&place), "{warnings:?}");
    }
    // Both reviews of the instances meet this error.
    let recursive = "* t\nX1 a s\n.subckt s p q=1\nV1 p 0 PWL(0 0 {q} 1)\nX2 p s\n.ends";
    let warnings = netlist_warnings(recursive, "t.cir");
    let recursion = warnings.iter().filter(|w| w.contains("recursive"));
    assert_eq!(recursion.count(), 1, "{warnings:?}");
}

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
    assert_eq!(result.time_points.len(), 1025);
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
