use spice_core::{
    analysis::{TransientAnalysis, TransientResult},
    circuit::Circuit,
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    netlist::AnalysisSpec,
    parser::{
        parse_netlist, parse_netlist_document, parse_netlist_full, parse_prepared_netlist,
        AnalysisDirective,
    },
    SpicError,
};

const RC: &str = "V1 in 0 1\nR1 in out 1k\nC1 out 0 1u\n";

fn inferred(session: &mut SimulationSession) -> TransientResult {
    let RunOutput::Transient { result, .. } = session.run(AnalysisRequest::Infer).unwrap() else {
        panic!("expected a transient");
    };
    result
}

#[test]
fn window_preserves_capacitor_history_and_uses_absolute_times() {
    let source = format!("{RC}.PARAM BEGIN=913u\n.TRAN 10u 2m {{BEGIN}} 2u\n");
    let mut session = SimulationSession::from_netlist(&source).unwrap();
    let out = session.circuit().get_node_index("out").unwrap();
    let RunOutput::Transient {
        result,
        time_step,
        stop_time,
        ..
    } = session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected a transient");
    };
    assert_eq!((time_step, stop_time), (10e-6, 2e-3));
    assert_eq!(result.time_points.first(), Some(&(913. * 1e-6)));
    assert_eq!(result.time_points.last(), Some(&stop_time));
    assert_eq!(result.time_points.len(), result.voltages.len());
    for pair in result.time_points.windows(2) {
        assert!(pair[0] < pair[1] && pair[1] - pair[0] <= 2e-6 + f64::EPSILON * stop_time);
    }
    // A 1 V step charges a 1 uF capacitor through 1 kOhm with a 1 ms time constant.
    // A 2 us startup step contributes at most 2 uV of backward Euler error.
    for (time, voltage) in result.node_voltage(out) {
        let exact = 1.0 - (-time / 1e-3).exp();
        assert!(
            (voltage - exact).abs() < 4e-6,
            "{time}: {voltage} vs {exact}"
        );
    }
}

#[test]
fn window_survives_materialization_and_retains_source_breakpoints() {
    let deck = "V1 in 0 PULSE(0 3 1u 0 0 8u 20u)\nR1 in 0 1k\n.TRANS 4u 12u 5u\n";
    let document = parse_netlist_document(deck).unwrap();
    assert_eq!(
        document.analyses,
        [AnalysisSpec::TransientWindow {
            step: 4e-6,
            stop: 12e-6,
            start: 5e-6,
            max_step: None
        }]
    );
    let parsed = parse_netlist_full(deck).unwrap();
    assert!(matches!(
        parsed.analyses.as_slice(),
        [AnalysisDirective::TranWindow { max_step: None, .. }]
    ));
    let prepared = parse_prepared_netlist(deck).unwrap().without_source_text();
    for mut session in [
        SimulationSession::from_document(&document).unwrap(),
        SimulationSession::from_parsed(parsed).unwrap(),
        SimulationSession::from_prepared(prepared).unwrap(),
    ] {
        let result = inferred(&mut session);
        assert_eq!(result.time_points[0], 5e-6);
        assert!((result.voltages[0][0] - 3.0).abs() < 1e-9);
        assert!(result.time_points.contains(&(1e-6 + 8e-6)));
        assert_eq!(result.time_points.last(), Some(&12e-6));
        assert!(result.voltages.last().unwrap()[0].abs() < 1e-9);
    }
}

#[test]
fn zero_start_preserves_the_original_adaptive_trace() {
    let mut plain = SimulationSession::from_netlist(&format!("{RC}.TRAN 1u 300u\n")).unwrap();
    assert!(matches!(plain.analyses(), [AnalysisSpec::Transient { .. }]));
    let mut window = SimulationSession::from_netlist(&format!("{RC}.TRAN 1u 300u 0\n")).unwrap();
    let expected = inferred(&mut plain);
    let actual = inferred(&mut window);
    assert_eq!(actual.time_points, expected.time_points);
    assert_eq!(actual.voltages, expected.voltages);
}

#[test]
fn max_step_applies_to_the_initial_step_and_all_hidden_steps() {
    let circuit = parse_netlist("V1 in 0 1\nR1 in out 1\nC1 out 0 1\n").unwrap();
    let out = circuit.get_node_index("out").unwrap();
    let mut analysis = TransientAnalysis::new(1., 0.5);
    analysis.timestep_controller.min_timestep = 0.25;
    let result = analysis.run_window(&circuit, 0.5, Some(0.25)).unwrap();
    assert_eq!(result.time_points, [0.5, 0.75, 1.]);
    // For tau=1, Euler at 1/4 gives V=1/5. A trapezoidal step to 1/2
    // gives V=(7*1/5 + 2)/9=17/45, up to the small shunt conductance.
    assert!((result.voltages[0][out - 1] - 17.0 / 45.0).abs() < 1e-9);
    assert_eq!(analysis.timestep_controller.max_timestep, 50.0);

    let cap = 1.0 / 4096.0;
    let small = TransientAnalysis::new(3. * cap, 1.);
    assert!(small.timestep_controller.min_timestep > cap);
    let result = small
        .run_window(&Circuit::new("empty"), 0., Some(cap))
        .unwrap();
    assert_eq!(result.time_points, [0., cap, 2. * cap, 3. * cap]);
}

#[test]
fn unsaved_steps_still_count_toward_the_work_limit() {
    let analysis = TransientAnalysis::new(100_002., 1.);
    let result = analysis.run_window(&Circuit::new("empty"), 100_001., Some(1.));
    assert!(matches!(result, Err(SpicError::Analysis(message)) if message.contains("step limit")));
}

#[test]
fn invalid_windows_fail_in_text_and_rust_requests() {
    for args in [
        "-1",
        "1",
        "2",
        "0 0",
        "0 -1",
        "0 unknown",
        "0 1 UIC",
        "0 1 2",
    ] {
        let deck = format!("{RC}.TRAN 0.1 1 {args}\n");
        assert!(
            matches!(
                SimulationSession::from_netlist(&deck),
                Err(SpicError::Parse(_))
            ),
            "{args}"
        );
    }
    let mut session = SimulationSession::from_netlist(RC).unwrap();
    for (start_time, max_step) in [
        (f64::NAN, None),
        (f64::INFINITY, None),
        (1., None),
        (-1., None),
        (0., Some(f64::NAN)),
        (0., Some(f64::INFINITY)),
        (0., Some(-1.)),
        (0., Some(0.)),
    ] {
        let result = session.run(AnalysisRequest::TransientWindow {
            time_step: 0.1,
            stop_time: 1.,
            start_time,
            max_step,
        });
        assert!(matches!(result, Err(SpicError::Analysis(_))));
    }
}
