use nalgebra::DVector;
use spice_core::{
    analysis::{
        measure::AnalysisKind, DCSweepResult, MeasureEvaluator, MeasureResult, Measurement,
    },
    circuit::Circuit,
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    parser::parse_prepared_netlist,
};

const SOURCES: &str = "V1 in 0 9\nV2 ref 0 1\nE1 twice 0 in 0 2\n";

fn check(results: &[MeasureResult], expected: &[(&str, f64)]) {
    assert_eq!(results.len(), expected.len());
    for (result, &(name, value)) in results.iter().zip(expected) {
        assert_eq!(result.name, name);
        assert!(
            (result.value - value).abs() < 1e-11,
            "{result:?} vs {value}"
        );
    }
}

fn report(session: &mut SimulationSession, expected: &[(&str, f64)]) {
    let RunOutput::Measurements { analysis, results } =
        session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected a DC measurement report");
    };
    assert_eq!(analysis, AnalysisKind::Dc);
    check(&results, expected);
}

#[test]
fn both_sweep_directions_use_signed_differential_voltages_and_the_actual_grid() {
    // Both grids visit -2 through 3 in unit steps. The requested stops
    // are bounds only. V(in,ref) = x - 1 ranges from -3 to 2 V.
    for (grid, direction, edge, from_mean, to_mean) in [
        ("-2 3.8 1", 1., "RISE", 0.25, -2.25),
        ("3 -2.8 -1", -1., "FALL", -2.25, 0.25),
    ] {
        let deck = format!(
            "{SOURCES}.measure dc Low MIN v ( in , ref )\n.DC V1 {grid}\n\
             .MEAS DC high MAX V(in,ref)\n.MEAS DC span PP V(in,ref)\n\
             .MEAS DC mean AVG V(in,ref)\n.MEAS DC rmsVal RMS V(in,ref)\n\
             .MEAS DC area INTEG V(in,ref)\n\
             .MEAS DC clipped INTEG V(in,ref) FROM=500m TO=-1.5\n\
             .MEAS DC reverse INTEG V(in,ref) FROM=-1.5 TO=500m\n\
             .MEAS DC middle RMS V(in,ref) FROM=-1.5 TO=500m\n\
             .MEAS DC neg MAX V(in,ref) FROM=-1.9 TO=-1.7\n\
             .MEAS DC fromMean AVG V(in,ref) FROM=-0.5\n\
             .MEAS DC toMean AVG V(in,ref) TO=-0.5\n\
             .MEAS DC atNeg FIND V(ref,twice) AT = -500m\n\
             .MEAS DC edge WHEN V(in,ref)=-1.25 {edge}=1\n\
             .MEAS DC sampled FIND V(twice,ref) WHEN V(ref,in)=1.25 CROSS=LAST\n"
        );
        let prepared = parse_prepared_netlist(&deck).unwrap().without_source_text();
        let mut session = SimulationSession::from_prepared(prepared).unwrap();
        report(
            &mut session,
            &[
                ("Low", -3.),
                ("high", 2.),
                ("span", 5.),
                ("mean", -0.5),
                ("rmsVal", (7_f64 / 3.).sqrt()),
                ("area", -2.5 * direction),
                ("clipped", -3. * direction),
                ("reverse", -3. * direction),
                ("middle", (31_f64 / 12.).sqrt()),
                ("neg", -2.7),
                ("fromMean", from_mean),
                ("toMean", to_mean),
                ("atNeg", 2.),
                ("edge", -0.25),
                ("sampled", -1.5),
            ],
        );
        assert_eq!(session.circuit().elements()[0].get_value(), 9.);
    }
}

#[test]
fn descending_trace_counts_crossings_in_traversal_order_and_weights_uneven_steps() {
    let mut circuit = Circuit::default();
    for name in ["ref", "trigger", "data"] {
        circuit.get_or_create_node(name);
    }
    let axis = [4., 3., 2., 0., -4., -5.];
    let sweep = DCSweepResult {
        source_name: "Vdrive".into(),
        source_values: axis.to_vec(),
        node_voltages: axis
            .into_iter()
            .zip([-1., 0., 0., 1., -1., 1.])
            .map(|(x, level)| DVector::from_vec(vec![0.5, 0.5 + level, 2. * x + 1.]))
            .collect(),
    };
    let mut evaluator = MeasureEvaluator::new();
    for query in [
        "first WHEN V(trigger,ref)=0",
        "next WHEN V(trigger,ref)=0 CROSS=2",
        "last WHEN V(trigger,ref)=0 RISE=LAST",
        "sample FIND V(data,ref) WHEN V(trigger,ref)=0 FALL=1",
        "mean AVG V(trigger,ref)",
        "rmsVal RMS V(trigger,ref)",
        "area INTEG V(trigger,ref)",
    ] {
        evaluator
            .add_measurement(Measurement::from_directive(&format!(".MEAS DC {query}")).unwrap());
    }
    // Arrival at the plateau counts once. Integrating the five segments
    // gives -1/2 for the signal and -8/3 for its square over an axis of -9.
    let results = evaluator
        .evaluate_dc_with_circuit(&circuit, &sweep)
        .unwrap();
    check(
        &results,
        &[
            ("first", 3.),
            ("next", -2.),
            ("last", -4.5),
            ("sample", -3.5),
            ("mean", 1. / 18.),
            ("rmsVal", (8_f64 / 27.).sqrt()),
            ("area", -0.5),
        ],
    );
    assert_eq!(evaluator.get_result("sample"), Some(-3.5));

    // A failure after a valid measurement must clear both old and partial results.
    for line in [
        ".MEAS DC bad MAX V(missing)",
        // A typed request can bypass the text parser's TRAN-only checks.
        ".MEAS TRAN bad WHEN V(trigger,ref)=0 TD=1",
        ".MEAS TRAN bad TRIG AT=1 TARG AT=2",
    ] {
        let mut bad = Measurement::from_directive(line).unwrap();
        bad.analysis_type = AnalysisKind::Dc;
        evaluator.add_measurement(bad);
        assert!(
            evaluator
                .evaluate_dc_with_circuit(&circuit, &sweep)
                .is_err(),
            "{line}"
        );
        assert!(evaluator.results.is_empty());
        evaluator.measurements.pop();
    }
    let corruptions: [fn(&mut DCSweepResult); 7] = [
        |s| s.source_values.clear(),
        |s| s.source_values[2] = f64::NAN,
        |s| s.source_values[2] = 3., // repeated coordinate
        |s| s.source_values[2] = 4., // change of direction
        |s| s.node_voltages.truncate(5),
        |s| s.node_voltages[2] = DVector::zeros(2),
        |s| s.node_voltages[2][1] = f64::INFINITY,
    ];
    for corrupt in corruptions {
        let mut bad = sweep.clone();
        corrupt(&mut bad);
        assert!(
            evaluator.evaluate_dc_with_circuit(&circuit, &bad).is_err(),
            "{bad:?}"
        );
        assert!(evaluator.results.is_empty());
    }
}

#[test]
fn singleton_allows_extrema_and_exact_find_but_has_no_interval_or_edge() {
    let deck = format!("{SOURCES}.DC V1 -2 -1.5 1\n");
    let mut session = SimulationSession::from_netlist(&format!(
        "{deck}.MEAS DC lo MIN V(in)\n.MEAS DC hi MAX V(in)\n\
         .MEAS DC span PP V(in)\n.MEAS DC here FIND V(in) AT=-2\n"
    ))
    .unwrap();
    report(
        &mut session,
        &[("lo", -2.), ("hi", -2.), ("span", 0.), ("here", -2.)],
    );
    for query in [
        "RMS V(in)",
        "AVG V(in)",
        "INTEG V(in)",
        "FIND V(in) AT=-1.75",
        "WHEN V(in)=-2",
    ] {
        let mut session =
            SimulationSession::from_netlist(&format!("{deck}.MEAS DC x {query}\n")).unwrap();
        assert!(session.run(AnalysisRequest::Infer).is_err(), "{query}");
    }
}

#[test]
fn current_resistance_and_temperature_sweeps_use_their_own_coordinates() {
    const GMIN: f64 = 1e-12;
    let circuit = ".TEMP 27\nI1 0 out 3m\nR1 out 0 1k\n";
    let voltage = |i: f64, r: f64| i / (1. / r + GMIN);
    for (grid, query, expected) in [
        (
            "I1 1m -1m -500u",
            "FIND V(out) AT=-750u",
            voltage(-750e-6, 1e3),
        ),
        (
            "R1 1k 3k 1k",
            "FIND V(out) AT=1.5k",
            0.5 * (voltage(3e-3, 1e3) + voltage(3e-3, 2e3)),
        ),
        ("TEMP 25 -25 -25", "INTEG V(out)", -50. * voltage(3e-3, 1e3)),
    ] {
        let mut session = SimulationSession::from_netlist(&format!(
            "{circuit}.DC {grid}\n.MEAS DC result {query}\n"
        ))
        .unwrap();
        report(&mut session, &[("result", expected)]);
        assert_eq!(session.circuit().elements()[0].get_value(), 3e-3);
        assert_eq!(session.circuit().elements()[1].get_value(), 1e3);
        assert_eq!(session.circuit().ambient_temperature_c(), Some(27.));
    }
}

#[test]
fn invalid_or_ambiguous_reports_fail_without_leaving_the_source_at_a_trial_value() {
    for directives in [
        "",
        ".OP",
        ".DC V1 0 1 1 V2 0 1 1",
        ".DC V1 0 1 1\n.DC V2 0 1 1",
        ".DC V1 0 1 1\n.AC LIN 1 1 1",
        ".DC V1 0 1 1\n.MEAS TRAN other MIN V(in)",
        ".DC V1 0 1 1\n.MEAS DC OK MIN V(in)",
        ".DC V1 0 1 1\n.MEAS DC bad MIN V(missing)",
        ".DC V1 -2 3.8 1\n.MEAS DC bad FIND V(in) AT=3.1",
        ".DC V1 3 -2.8 -1\n.MEAS DC bad AVG V(in) FROM=-2.1",
        ".DC V1 3 -2.8 -1\n.MEAS DC bad WHEN V(in)=0 RISE=1",
    ] {
        let mut session = SimulationSession::from_netlist(&format!(
            "{SOURCES}.MEAS DC ok MAX V(in)\n{directives}\n"
        ))
        .unwrap();
        assert!(session.run(AnalysisRequest::Infer).is_err(), "{directives}");
        assert_eq!(session.circuit().elements()[0].get_value(), 9.);
    }
    for query in [
        "WHEN V(in)=0 TD=1",
        "FIND V(in) WHEN V(ref)=0 TD=1",
        "TRIG AT=0 TARG AT=1",
        "FIND V(in) AT=NaN",
        "RMS V(in) FROM=1 FROM=2",
    ] {
        assert!(
            Measurement::from_directive(&format!(".MEAS DC x {query}")).is_err(),
            "{query}"
        );
    }
}
