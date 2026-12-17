use spice_core::circuit::elements::VT;
use spice_core::{
    analysis::{DCAnalysis, DCSweepAnalysis, ParamSweepAnalysis, TransferFunctionAnalysis},
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    parser::parse_netlist,
    SpicError,
};

const DIVIDER: &str = "* Divider\nV1 in 0 9\nR1 in out 1k\nR2 out 0 2k\n";

fn close(actual: f64, expected: f64) {
    // Includes the kernel's 1 pS shunt per non-ground node.
    assert!(
        (actual - expected).abs() <= 1e-8 * expected.abs().max(1.0),
        "{actual} != {expected}"
    );
}

#[test]
fn divider_transfer_uses_series_input_and_parallel_output_resistance() {
    let mut session = SimulationSession::from_netlist(DIVIDER).unwrap();
    let RunOutput::TransferFunction { result } = session
        .run(AnalysisRequest::TransferFunction {
            input_source: "v1".into(),
            output_node: "out".into(),
        })
        .unwrap()
    else {
        panic!("expected transfer function")
    };
    close(result.gain, 2.0 / 3.0);
    close(result.input_impedance, 3000.);
    close(result.output_impedance, 2000. / 3.);
    assert_eq!(session.circuit().elements()[0].get_value(), 9.);
}

#[test]
fn signed_transresistance_and_ground_reference() {
    let mut circuit = parse_netlist("* Current sink\nI1 out 0 2m\nR1 out 0 200\n").unwrap();
    let tf = TransferFunctionAnalysis::new();
    let result = tf.run(&mut circuit, "I1", "out").unwrap();
    close(result.gain, -200.);
    close(result.input_impedance, 200.);
    close(result.output_impedance, 200.);
    let ground = tf.run(&mut circuit, "I1", "0").unwrap();
    assert_eq!((ground.gain, ground.output_impedance), (0., 0.));
    assert!(tf.run(&mut circuit, "R1", "out").is_err());
}

#[test]
fn transfer_uses_the_operating_point_diode_conductance() {
    let mut circuit = parse_netlist(
        "* Forward bias\nV1 in 0 5\nR1 in out 1k\nD1 out 0 DM\n.MODEL DM D IS=1e-14 N=1\n",
    )
    .unwrap();
    let v = DCAnalysis::new().run(&circuit).unwrap()[circuit.get_node_index("out").unwrap() - 1];
    // KCL gives Id and the Shockley derivative gives rd = VT/(Id + Is).
    let rd = VT / ((5. - v) / 1000. + 1e-14);
    let tf = TransferFunctionAnalysis::new()
        .run(&mut circuit, "V1", "out")
        .unwrap();
    assert!((tf.gain - rd / (1000. + rd)).abs() < 1e-6);
    assert!((tf.output_impedance - 1000. * rd / (1000. + rd)).abs() < 1e-3);
}

#[test]
fn ordinary_dc_and_source_sweeps_refuse_unconverged_results() {
    let mut circuit = parse_netlist(DIVIDER).unwrap();
    let mut dc = DCAnalysis::new();
    dc.newton.max_iterations = 1;
    assert!(matches!(
        dc.run(&circuit),
        Err(SpicError::ConvergenceFailed { iterations: 1 })
    ));
    let sweep = DCSweepAnalysis { newton: dc.newton };
    assert!(matches!(
        sweep.sweep_1d(&mut circuit, "V1", 1., 3., 3),
        Err(SpicError::ConvergenceFailed { iterations: 1 })
    ));
    assert_eq!(circuit.elements()[0].get_value(), 9.);
    dc.newton.vntol = f64::INFINITY;
    assert!(matches!(dc.run(&circuit), Err(SpicError::Analysis(_))));
}

#[test]
fn inferred_dc_uses_signed_increment_and_never_stretches_the_grid() {
    for (operands, expected) in [
        ("0 1 0.3", vec![0., 0.3, 0.6, 0.9]),
        ("0.3 0 -0.1", vec![0.3, 0.2, 0.1, 0.]),
        ("0 3f 1f", vec![0., 1e-15, 2e-15, 3e-15]),
        ("0 0.01 1", vec![0.]),
    ] {
        let mut session =
            SimulationSession::from_netlist(&format!("{DIVIDER}.dc v1 {operands}\n")).unwrap();
        let RunOutput::DcSweep { result, .. } = session.run(AnalysisRequest::Infer).unwrap() else {
            panic!("expected DC sweep")
        };
        assert_eq!(result.source_values, expected);
        let out = session.circuit().get_node_index("out").unwrap() - 1;
        for (v, vin) in result.node_voltages.iter().zip(expected) {
            close(v[out], 2. * vin / 3.);
        }
        assert_eq!(session.circuit().elements()[0].get_value(), 9.);
    }
}

#[test]
fn invalid_dc_grids_and_non_sources_are_refused_without_mutation() {
    for operands in ["V1 0 1 0", "V1 0 1 -1", "V1 1 0 1", "V1 0 1 1p", "R1 1 5 1"] {
        let mut session =
            SimulationSession::from_netlist(&format!("{DIVIDER}.dc {operands}\n")).unwrap();
        assert!(session.run(AnalysisRequest::Infer).is_err(), "{operands}");
        assert_eq!(session.circuit().elements()[0].get_value(), 9.);
    }
    let mut circuit = parse_netlist(DIVIDER).unwrap();
    for (start, end, n) in [
        (0., 1., 0),
        (0., 1., usize::MAX),
        (f64::NAN, 1., 2),
        (-1., f64::INFINITY, 2),
    ] {
        assert!(DCSweepAnalysis::new()
            .sweep_1d(&mut circuit, "V1", start, end, n)
            .is_err());
    }
}

#[test]
fn both_source_sweep_apis_solve_each_diode_bias_and_only_return_nodes() {
    let mut circuit =
        parse_netlist("* Bias\nV1 in 0 5\nR1 in out 1k\nD1 out 0 DM\n.MODEL DM D IS=1e-14 N=1\n")
            .unwrap();
    let out = circuit.get_node_index("out").unwrap() - 1;
    let a = DCSweepAnalysis::new()
        .sweep_1d(&mut circuit, "V1", 1., 5., 3)
        .unwrap();
    let b = ParamSweepAnalysis::new()
        .sweep_source(&mut circuit, "V1", 1., 5., 3)
        .unwrap();
    assert_eq!(a.node_voltages, b.node_voltages);
    for (row, vin) in b.node_voltages.iter().zip(b.step_values) {
        assert_eq!(row.len(), circuit.node_count() - 1);
        let current = 1e-14 * (row[out] / VT).exp_m1();
        assert!(((vin - row[out]) / 1000. - current).abs() < 2e-7);
    }
}

#[test]
fn dc_and_small_signal_analyses_follow_switch_bias() {
    for (control, switch) in [
        (
            "VC ctl 0 1",
            "S1 in out ctl 0 SM\n.MODEL SM SW RON=1 ROFF=1Meg VT=0.5",
        ),
        (
            "VC ctl 0 1\nRC ctl 0 1k",
            "W1 in out VC WM\n.MODEL WM CSW RON=1 ROFF=1Meg IT=0.5m",
        ),
    ] {
        let mut circuit = parse_netlist(&format!(
            "* Switch\nV1 in 0 DC 5 AC 1\n{control}\n{switch}\nR1 out 0 1k\n"
        ))
        .unwrap();
        let out = circuit.get_node_index("out").unwrap() - 1;
        let sweep = DCSweepAnalysis::new()
            .sweep_1d(&mut circuit, "VC", 0., 1., 2)
            .unwrap();
        close(sweep.node_voltages[0][out], 5. * 1000. / 1_001_000.);
        close(sweep.node_voltages[1][out], 5. * 1000. / 1001.);
        let ac = spice_core::analysis::ACAnalysis::new(1., 1., 1)
            .run(&circuit)
            .unwrap();
        close(ac[0].voltages[out].re, 1000. / 1001.);
        let tf = TransferFunctionAnalysis::new()
            .run(&mut circuit, "V1", "out")
            .unwrap();
        close(tf.gain, 1000. / 1001.);
    }
}

#[test]
fn switch_feedback_without_a_consistent_state_is_not_a_solution() {
    let circuit = parse_netlist("* Oscillating switch\nV1 in 0 1\nR1 in out 100\nS1 out 0 out 0 SM\n.MODEL SM SW RON=1 ROFF=1Meg VT=0.5\n").unwrap();
    assert!(matches!(
        DCAnalysis::new().run(&circuit),
        Err(SpicError::ConvergenceFailed { .. })
    ));
}

#[test]
fn transfer_directive_round_trips_through_the_parser_and_engine() {
    let deck = format!("{DIVIDER}.tf v(out) V1 ; gain\n.end\n");
    let parsed = spice_core::parser::parse_netlist_full(&deck).unwrap();
    for mut session in [
        SimulationSession::from_netlist(&deck).unwrap(),
        SimulationSession::from_parsed(parsed).unwrap(),
    ] {
        let RunOutput::TransferFunction { result } = session.run(AnalysisRequest::Infer).unwrap()
        else {
            panic!("expected transfer function")
        };
        close(result.gain, 2. / 3.);
        close(result.input_impedance, 3000.);
        close(result.output_impedance, 2000. / 3.);
    }
}

#[test]
fn unsupported_transfer_directives_do_not_fall_back_to_dc() {
    for operands in [
        "",
        "V(out)",
        "V() V1",
        "V(out,in,0) V1",
        "V(out,) V1",
        "V(,in) V1",
        "I(V1) V1",
        "V(out) V1 extra",
    ] {
        let deck = format!("{DIVIDER}.TF {operands}\n");
        assert!(matches!(SimulationSession::from_netlist(&deck),
            Err(SpicError::Parse(message)) if message.contains(".TF")));
    }
}

#[test]
fn statistical_and_sensitivity_trials_recompute_the_diode_operating_point() {
    use spice_core::analysis::{MonteCarloAnalysis, SensitivityAnalysis, WorstCaseAnalysis};
    let mut circuit =
        parse_netlist("* Diode\nI1 0 out 1m\nD1 out 0 DM\n.MODEL DM D IS=1e-14 N=1\n").unwrap();
    let expected = VT * (1e-3_f64 / 1e-14).ln_1p();
    let mc = MonteCarloAnalysis::new().with_runs(2).with_tolerance(0.);
    let samples = mc.run(&mut circuit, "out", None).unwrap();
    let corners = WorstCaseAnalysis::new()
        .with_tolerance(0.)
        .run(&mut circuit, "out")
        .unwrap();
    let sensitivity = SensitivityAnalysis::new().run(&mut circuit, "out").unwrap();
    for value in [
        samples.mean,
        corners.best_value,
        corners.worst_value,
        sensitivity.output_voltage,
    ] {
        assert!((value - expected).abs() < 2e-6, "{value} vs {expected}");
    }
    assert!(mc.run(&mut circuit, "out", Some(f64::NAN)).is_err());
    assert!(mc
        .with_runs(usize::MAX)
        .run(&mut circuit, "out", None)
        .is_err());
}

#[test]
fn differential_tf_survives_round_trips_and_includes_the_shared_load() {
    use spice_core::parser::{parse_netlist_full, parse_prepared_netlist};
    let bridge = "V1 in 0 5\nR1 in a 1k\nR2 a 0 3k\nR3 in b 3k\nR4 b 0 1k\nR5 a b 1.5k\n";
    for (p, n, sign) in [("a", "b", 1.), ("b", "a", -1.)] {
        let deck = format!("{bridge}.tf V( {p} , {n} ) V1 ; bridge\n");
        let prepared = parse_prepared_netlist(&deck).unwrap().without_source_text();
        for mut session in [
            SimulationSession::from_netlist(&deck).unwrap(),
            SimulationSession::from_prepared(prepared).unwrap(),
            SimulationSession::from_parsed(parse_netlist_full(&deck).unwrap()).unwrap(),
        ] {
            let RunOutput::TransferFunction { result } =
                session.run(AnalysisRequest::Infer).unwrap()
            else {
                panic!("expected transfer function")
            };
            assert_eq!(result.output_node, format!("V({p},{n})"));
            close(result.gain, sign * 0.25);
            close(result.input_impedance, 12000. / 7.);
            close(result.output_impedance, 750.);
        }
    }
}
