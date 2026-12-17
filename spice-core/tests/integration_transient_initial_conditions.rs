use spice_core::{
    analysis::{TransientAnalysis, TransientResult},
    circuit::elements::VT,
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    parser::{parse_netlist, parse_prepared_netlist},
};

fn simulate(deck: &str) -> (SimulationSession, TransientResult) {
    let prepared = parse_prepared_netlist(deck).unwrap().without_source_text();
    let mut session = SimulationSession::from_prepared(prepared).unwrap();
    let RunOutput::Transient { result, .. } = session.run(AnalysisRequest::Infer).unwrap() else {
        panic!("expected a transient")
    };
    assert_eq!(result.num_nodes(), session.circuit().node_count() - 1);
    assert_eq!(result.time_points.len(), result.voltages.len());
    assert!(result.time_points.windows(2).all(|t| t[1] > t[0]));
    (session, result)
}

// Both RC and L/R are 1 ms. A maximum step of 1 µs bounds the error of
// the startup Euler step to under 4 µV for even the largest swing here.
fn check_decay(
    session: &SimulationSession,
    trace: &TransientResult,
    node: &str,
    initial: f64,
    final_value: f64,
) {
    let index = session.circuit().get_node_index(node).unwrap();
    for (time, actual) in trace.node_voltage(index) {
        let expected = final_value + (initial - final_value) * (-time / 1e-3).exp();
        assert!(
            (actual - expected).abs() < 5e-6,
            "V({node}) at {time} s, got {actual}, expected {expected}"
        );
    }
}

const BIASED: &str = "V1 src 0 3\nR1 src cap 1k\nC1 cap 0 1u IC=-1\n\
                      R2 src coil 100\nL1 coil 0 100m IC=-10m\n";

#[test]
fn inferred_tran_biases_both_reactive_devices_and_ignores_ic_without_uic() {
    let (session, result) = simulate(&format!("{BIASED}.TRAN 1u 2m\n"));
    assert_eq!(result.time_points.first(), Some(&0.));
    assert_eq!(result.time_points.last(), Some(&2e-3));
    // The initial capacitor voltage is 3 V. The 30 mA DC current through
    // L1 must also seed its history, or V(coil) will jump on the next step.
    check_decay(&session, &result, "cap", 3., 3.);
    check_decay(&session, &result, "coil", 0., 0.);
}

#[test]
fn initial_transient_bias_uses_waveform_values_at_zero_and_preserves_explicit_dc() {
    let deck = "V1 src 0 DC 7 SIN(2 1 1k)\nR1 src cap 1k\nC1 cap 0 1u\n\
                I2 0 probe DC 8m PWL(0 1m 100u 1m)\nR2 probe 0 1k\n.TRAN 1u 50u\n";
    let (mut session, result) = simulate(deck);
    assert_eq!(result.time_points[0], 0.);
    let RunOutput::OperatingPoint { voltages, .. } =
        session.run(AnalysisRequest::OperatingPoint).unwrap()
    else {
        panic!("expected a DC operating point")
    };
    for (node, initial, dc) in [("src", 2., 7.), ("cap", 2., 7.), ("probe", 1., 8.)] {
        let i = session.circuit().get_node_index(node).unwrap() - 1;
        assert!((result.voltages[0][i] - initial).abs() < 1e-7, "{node}");
        assert!((voltages[i] - dc).abs() < 1e-7, "{node}");
    }
}

#[test]
fn zero_delay_pulses_bias_the_loads_before_the_edge() {
    let deck = "V1 src 0 DC 9 PULSE(2 5 0 0 0 3m 10m)\nR1 src a 1k\nC1 a 0 1u\n\
                I2 0 b DC 8m PULSE(1m 3m 0 0 0 3m 10m)\nR2 b 0 1k\nC2 b 0 1u\n\
                .TRAN 1u 2m 0 1u\n";
    let (session, result) = simulate(deck);
    let src = session.circuit().get_node_index("src").unwrap() - 1;
    assert_eq!(result.time_points[0], 0.);
    assert!((result.voltages[0][src] - 2.).abs() < 1e-8);
    assert!((result.voltages[1][src] - 5.).abs() < 1e-8);
    check_decay(&session, &result, "a", 2., 5.);
    check_decay(&session, &result, "b", 1., 3.);
}

#[test]
fn nonlinear_bias_is_present_at_zero_and_maintained_without_a_startup_ramp() {
    let deck = "I1 0 out 1m\nD1 out 0 DM\n.MODEL DM D(IS=1e-14)\nC1 out 0 1u\n.TRAN 1u 100u\n";
    let (session, result) = simulate(deck);
    let bias = VT * 1e11_f64.ln_1p();
    assert_eq!(result.time_points[0], 0.);
    check_decay(&session, &result, "out", bias, bias);
}

#[test]
fn uic_defaults_to_zero_capacitor_voltage_and_zero_inductor_current() {
    let deck = "V1 src 0 3\nR1 src cap 1k\nC1 cap 0 1u\n\
                R2 src coil 100\nL1 coil 0 100m\n.TRAN 1u 2m 0 1u uIc\n";
    let (session, result) = simulate(deck);
    assert_eq!(result.time_points[0], 0.);
    assert_eq!(result.time_points.last(), Some(&2e-3));
    check_decay(&session, &result, "src", 3., 3.);
    check_decay(&session, &result, "cap", 0., 3.);
    check_decay(&session, &result, "coil", 3., 0.);
}

#[test]
fn signed_ic_uses_terminal_order_and_the_initial_network_includes_all_sources() {
    for devices in [
        "C1 cap ref 1u IC=-2\nL1 coil ref 100m ic=-10m",
        "C1 ref cap 1u ic=2\nL1 ref coil 100m IC=10m",
    ] {
        let deck = format!(
            "V1 src 0 3\nV2 ref 0 -1\nIboost ref cap 1m\nR1 src cap 1k\nR2 src coil 100\n\
             R3 src other 1k\nC2 other ref 1u\n{devices}\n.TRAN 1u 2m 0 1u UIC\n"
        );
        let (session, result) = simulate(&deck);
        assert_eq!(result.time_points[0], 0.);
        assert_eq!(result.time_points.last(), Some(&2e-3));
        // Vcap(0) = -1 - 2, Vcap(infinity) = 3 + 1 mA × 1 kΩ.
        // The -10 mA initial current puts Vcoil(0) one volt above Vsrc.
        check_decay(&session, &result, "cap", -3., 4.);
        check_decay(&session, &result, "coil", 4., -1.);
        check_decay(&session, &result, "other", -1., 3.);
    }
}

#[test]
fn consistent_parallel_and_looped_capacitors_retain_every_charge_history() {
    // The parallel pair totals 1 µF. In the symmetric loop, a and b
    // remain opposite so each sees 250 nF + 2 × 375 nF = 1 µF.
    let deck = "R1 out 0 1k\nC1 out 0 400n IC=3\nC2 0 out 600n IC=-3\n\
                Ra a 0 1k\nRb b 0 1k\nCa a 0 250n IC=3\nCb b 0 250n IC=-3\n\
                Cab a b 375n IC=6\n.TRAN 1u 2m 0 1u UIC\n";
    let (session, result) = simulate(deck);
    assert_eq!(result.time_points[0], 0.);
    assert_eq!(result.time_points.last(), Some(&2e-3));
    for (node, initial) in [("out", 3.), ("a", 3.), ("b", -3.)] {
        check_decay(&session, &result, node, initial, 0.);
    }
}

#[test]
fn inconsistent_initial_voltage_constraints_fail_before_integration() {
    for (devices, offending) in [
        ("C1 a 0 1u IC=1\nC2 0 a 1u", "C2"),
        ("C1 a 0 1u IC=1\nV1 a 0 2", "C1"),
        ("Ca a 0 1u IC=3\nCb b 0 1u IC=-3\nCab a b 1u IC=5", "Cab"),
    ] {
        let deck = format!("{devices}\n.TRAN 1u 2m UIC\n");
        let mut session = SimulationSession::from_netlist(&deck).unwrap();
        let error = session.run(AnalysisRequest::Infer).unwrap_err();
        assert!(
            matches!(error, spice_core::SpicError::Analysis(ref msg)
                if msg.contains("UIC") && msg.contains(offending)),
            "{error}"
        );
    }
}

#[test]
fn an_isolated_lc_tank_retains_both_initial_energy_terms() {
    let deck = "C1 out 0 1u IC=1\nL1 out 0 1 IC=-0.5m\n.TRAN 10n 2.4m UIC\n";
    let (session, result) = simulate(deck);
    let out = session.circuit().get_node_index("out").unwrap();
    assert_eq!(result.time_points[0], 0.);
    assert_eq!(result.time_points.last(), Some(&2.4e-3));
    // V'' = -V/(LC), with V(0) = 1 V and V'(0) = -I(0)/C = 500 V/s.
    for (time, voltage) in result.node_voltage(out) {
        let phase = 1000. * time;
        let expected = phase.cos() + 0.5 * phase.sin();
        assert!((voltage - expected).abs() < 1e-6, "{time} s, V={voltage}");
    }
}

#[test]
fn hidden_startup_and_measurements_use_the_same_precharged_history() {
    let deck = "R1 out 0 1k\nC1 out 0 1u IC=2\n.TRAN 10u 2m 333u 1u UIC\n";
    let (session, result) = simulate(deck);
    assert_eq!(result.time_points.first(), Some(&333e-6));
    assert_eq!(result.time_points.last(), Some(&2e-3));
    check_decay(&session, &result, "out", 2., 0.);

    let report = format!("{deck}.MEAS TRAN half WHEN V(out)=1 FALL=1\n");
    let mut session = SimulationSession::from_netlist(&report).unwrap();
    let RunOutput::Measurements { results, .. } = session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected a transient measurement")
    };
    assert_eq!(results.len(), 1);
    assert!((results[0].value - 1e-3 * 2_f64.ln()).abs() < 3e-9);
}

#[test]
fn explicit_rust_run_retains_the_original_zero_state() {
    let circuit = parse_netlist(BIASED).unwrap();
    let mut analysis = TransientAnalysis::new(1e-3, 1e-6);
    analysis.timestep_controller.max_timestep = 1e-6;
    let trace = analysis.run(&circuit).unwrap();
    assert_eq!(trace.time_points[0], 0.);
    assert!(trace.voltages[0].iter().all(|&v| v == 0.));
    let last = trace.voltages.last().unwrap();
    let cap = circuit.get_node_index("cap").unwrap() - 1;
    let coil = circuit.get_node_index("coil").unwrap() - 1;
    let decay = (-1_f64).exp();
    assert!((last[cap] - 3. * (1. - decay)).abs() < 5e-6);
    assert!((last[coil] - 3. * decay).abs() < 5e-6);
}
