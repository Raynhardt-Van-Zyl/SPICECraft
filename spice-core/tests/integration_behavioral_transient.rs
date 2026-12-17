use spice_core::circuit::elements::VT;
use spice_core::{
    analysis::TransientAnalysis,
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    parser::parse_netlist,
    solver::IntegrationMethod,
    SpicError,
};

fn fixed_steps() -> TransientAnalysis {
    let mut analysis =
        TransientAnalysis::new(2.0, 1.0).with_method(IntegrationMethod::BackwardEuler);
    analysis.timestep_controller.min_timestep = 1.0;
    analysis.timestep_controller.max_timestep = 1.0;
    analysis
}

fn check(actual: f64, expected: f64) {
    // Allow for the 1 pS shunt at each node.
    assert!((actual - expected).abs() < 1e-9, "{actual} vs {expected}");
}

#[test]
fn netlist_transient_recomputes_gain_and_offset_at_each_trial_time() {
    let mut session = SimulationSession::from_netlist(
        ".TITLE Time-varying gain\n\
         .PARAM GAIN=2\n\
         Bdrive out ref V={GAIN*TIME*V(IN,ref)+SIN(TIME)}\n\
         Vin in 0 PWL(0 0 1 4 2 0)\n\
         Vref ref 0 1\n\
         .TRAN 0.25 2\n",
    )
    .unwrap();
    let RunOutput::Transient { nodes, result, .. } = session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected a transient trace");
    };
    let out = nodes.iter().position(|name| name == "out").unwrap();
    assert_eq!(result.time_points.last(), Some(&2.0));
    for (&t, row) in result.time_points.iter().zip(&result.voltages).skip(1) {
        let input = 4.0 * t.min(2.0 - t);
        check(row[out], 1.0 + 2.0 * t * (input - 1.0) + t.sin());
    }
}

#[test]
fn current_source_feedback_is_solved_together_with_the_capacitor() {
    let circuit = parse_netlist("B1 0 out I={1-V(out)}\nC1 out 0 1\n").unwrap();
    let trace = fixed_steps().run(&circuit).unwrap();
    assert_eq!(trace.time_points, [0.0, 1.0, 2.0]);
    // C=1 F, h=1 s. v_n - v_(n-1) = 1 - v_n.
    check(trace.voltages[1][0], 0.5);
    check(trace.voltages[2][0], 0.75);
}

#[test]
fn named_branch_currents_use_the_new_voltage_and_inductor_history() {
    let circuit = parse_netlist(
        "Bprobe probe 0 V={I(Xcoil.L1)-I(Vin)}\n\
         Vin in 0 1\n\
         .SUBCKT winding pin\nL1 pin 0 1\n.ENDS\n\
         Xcoil in winding\n",
    )
    .unwrap();
    let probe = circuit.get_node_index("probe").unwrap() - 1;
    // One volt across one henry ramps I(L1) up by 1 A/s. Vin supplies it.
    let trace = fixed_steps().run(&circuit).unwrap();
    check(trace.voltages[1][probe], 2.0);
    check(trace.voltages[2][probe], 4.0);
}

#[test]
fn forward_and_self_references_to_behavioral_branches_are_simultaneous() {
    let circuit = parse_netlist(
        "Bmirror 0 copy I={-I(Bdrive)}\n\
         Bdrive load 0 V={TIME + I(Bdrive)}\n\
         R1 load 0 1\nR2 copy 0 3\n",
    )
    .unwrap();
    let trace = fixed_steps().run(&circuit).unwrap();
    let load = circuit.get_node_index("load").unwrap() - 1;
    let copy = circuit.get_node_index("copy").unwrap() - 1;
    for (&t, row) in trace.time_points.iter().zip(&trace.voltages).skip(1) {
        // I(Bdrive) = -V(load), so V(load) = t/2. The mirror injects t/2 A.
        check(row[load], t / 2.0);
        check(row[copy], 1.5 * t);
    }
}

#[test]
fn scalar_voltage_keeps_its_series_resistance_and_has_a_signed_branch() {
    let circuit =
        parse_netlist("B1 out 0 V={2*TIME}\nRload out 0 1u\nB2 probe 0 V={-1u*I(B1)}\n").unwrap();
    let trace = fixed_steps().run(&circuit).unwrap();
    let out = circuit.get_node_index("out").unwrap() - 1;
    let probe = circuit.get_node_index("probe").unwrap() - 1;
    // The 1 µΩ source resistance and load split the drive in half.
    for (&t, row) in trace.time_points.iter().zip(&trace.voltages).skip(1) {
        check(row[out], t);
        check(row[probe], t);
    }
}

#[test]
fn invalid_and_non_affine_references_report_the_source_and_sample_time() {
    for (expr, reason, time) in [
        ("I(R1)", "supported transient branch current", "1e0"),
        ("0*I(Missing)", "unknown device", "1e0"),
        ("V(absent)-V(absent)", "unknown node", "1e0"),
        ("V(in)*V(out)", "non-affine", "1e0"),
        ("V(in)/(2-TIME)", "division by zero", "2e0"),
        ("1/(2-TIME)", "division by zero", "2e0"),
        ("EXP(500*TIME)*V(in)", "non-finite", "2e0"),
    ] {
        let deck = format!("Vin in 0 1\nBbad out 0 V={{{expr}}}\nR1 out 0 1\n");
        let circuit = parse_netlist(&deck).unwrap();
        match fixed_steps().run(&circuit) {
            Err(SpicError::Analysis(message)) => {
                assert!(
                    message.contains("Bbad")
                        && message.contains(reason)
                        && message.contains(&format!("t={time} s")),
                    "{expr}: {message}"
                );
            }
            _ => panic!("{expr} should be rejected as an invalid behavioral source"),
        }
    }
}

#[test]
fn nonlinear_bias_iterations_retain_the_time_dependent_behavioral_current() {
    let circuit = parse_netlist(
        "B1 0 terminal I={1m*(TIME-V(terminal))}\n\
         D1 terminal 0 DM\n.MODEL DM D IS=1e-14 N=1\n",
    )
    .unwrap();
    let trace = fixed_steps().run(&circuit).unwrap();
    // KCL at each converged step equates source and Shockley diode currents.
    for (&t, row) in trace.time_points.iter().zip(&trace.voltages).skip(1) {
        let v = row[0];
        let source = 1e-3 * (t - v);
        let diode = 1e-14 * (v / VT).exp_m1();
        assert!((source - diode).abs() < 2e-10, "t={t}, v={v}");
    }
}
