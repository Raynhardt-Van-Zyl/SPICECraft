use spice_core::{
    analysis::{DCAnalysis, TransientAnalysis},
    parser::parse_netlist,
    solver::IntegrationMethod,
};

const VT: f64 = 1.380649e-23 * 300.15 / 1.602176634e-19;
const DIODE: &str = "V1 in 0 5\nR1 in out 1k\nD1 out 0 DM\n.MODEL DM D IS=1e-14 N=1\n";

fn check_kcl(residual: f64) {
    // Includes 1 pS shunts at non-ground nodes.
    assert!(residual.abs() < 2e-10, "KCL residual {residual} A");
}

#[test]
fn first_sample_matches_diode_operating_point_and_shockley_current() {
    let circuit = parse_netlist(DIODE).unwrap();
    let out = circuit.get_node_index("out").unwrap() - 1;
    let dc = DCAnalysis::new().run(&circuit).unwrap();
    let trace = TransientAnalysis::new(1e-6, 1e-6).run(&circuit).unwrap();
    let v = trace.voltages[1][out];
    check_kcl((5.0 - v) / 1e3 - 1e-14 * (v / VT).exp_m1());
    assert!((dc[out] - v).abs() < 1e-8);
}

#[test]
fn first_sample_rebiases_mosfet_and_bipolar_transistor() {
    let circuit = parse_netlist(
        "V1 supply 0 5\nVG gate 0 1.2\nVB base 0 0.65\n\
         RD supply drain 10k\nRC supply collector 1k\n\
         M1 drain gate 0 0 NM W=10u L=1u\nQ1 collector base 0 QN\n\
         .MODEL NM NMOS VTO=0.7 KP=20u LAMBDA=0\n.MODEL QN NPN IS=1e-15 BF=100\n",
    )
    .unwrap();
    let trace = TransientAnalysis::new(1e-6, 1e-6).run(&circuit).unwrap();
    let d = trace.voltages[1][circuit.get_node_index("drain").unwrap() - 1];
    let c = trace.voltages[1][circuit.get_node_index("collector").unwrap() - 1];
    // Saturated NMOS and forward-active NPN. The reverse biased collector
    // junction contributes at most a few fA in this test.
    let id = 0.5 * 20e-6 * 10.0 * (1.2_f64 - 0.7).powi(2);
    let ic = 1e-15 * (0.65_f64 / VT).exp_m1();
    check_kcl((5.0 - d) / 1e4 - id);
    check_kcl((5.0 - c) / 1e3 - ic);
}

#[test]
fn capacitor_history_is_fixed_through_each_diode_iteration() {
    let circuit = parse_netlist(&format!("{DIODE}C1 out 0 1u\n")).unwrap();
    let out = circuit.get_node_index("out").unwrap() - 1;
    for method in [
        IntegrationMethod::BackwardEuler,
        IntegrationMethod::Trapezoidal,
    ] {
        let mut analysis = TransientAnalysis::new(5e-4, 1e-4).with_method(method);
        analysis.timestep_controller.min_timestep = 1e-4;
        analysis.timestep_controller.max_timestep = 1e-4;
        let trace = analysis.run(&circuit).unwrap();
        let mut previous_current = 0.0;
        for (index, (times, samples)) in trace
            .time_points
            .windows(2)
            .zip(trace.voltages.windows(2))
            .enumerate()
        {
            let v = samples[1][out];
            let capacitive = 1e-6 * (v - samples[0][out]) / (times[1] - times[0]);
            let current = if method == IntegrationMethod::Trapezoidal && index > 0 {
                2.0 * capacitive - previous_current
            } else {
                capacitive
            };
            check_kcl((5.0 - v) / 1e3 - 1e-14 * (v / VT).exp_m1() - current);
            previous_current = current;
        }
    }
}

#[test]
fn voltage_and_current_switches_change_at_the_control_edge() {
    for switch in [
        "S1 in out control 0 SM\n.MODEL SM SW RON=1 ROFF=1Meg VT=0.5",
        "W1 in out Vs WM\n.MODEL WM CSW RON=1 ROFF=1Meg IT=0.5m",
    ] {
        let circuit = parse_netlist(&format!(
            "V1 in 0 5\nVC control 0 PULSE(0 1 1 0 0 1 4)\nRC control s 1k\nVs s 0 0\n{switch}\nR1 out 0 1k\n"
        ))
        .unwrap();
        let out = circuit.get_node_index("out").unwrap() - 1;
        let mut analysis = TransientAnalysis::new(2.0, 1.0);
        analysis.timestep_controller.min_timestep = 1.0;
        let trace = analysis.run(&circuit).unwrap();
        // Each edge has a sample just before it, with the switch still in
        // its former state.
        assert_eq!(trace.time_points, [0.0, 0.999999, 1.0, 1.999999, 2.0]);
        let (closed, open) = (5.0 * 1000.0 / 1001.0, 5.0 * 1000.0 / 1_001_000.0);
        for (volts, exact) in trace.voltages[1..].iter().zip([open, closed, closed, open]) {
            assert!((volts[out] - exact).abs() < 1e-8, "{} {exact}", volts[out]);
        }
    }
}

#[test]
fn rejected_switch_cycle_does_not_charge_the_capacitor() {
    // With a one-second Euler step the open switch predicts 0.5 V, which
    // closes it and predicts 0.01 V, reopening it forever. Two half-steps
    // give 1/6 V and 4/9 V, both below the threshold.
    let circuit = parse_netlist(
        "V1 in 0 PWL(0 0 1 1)\nR1 in out 1\nC1 out 0 1\nS1 out 0 out 0 SM\n\
         .MODEL SM SW RON=0.01 ROFF=1e12 VT=0.47\n",
    )
    .unwrap();
    let out = circuit.get_node_index("out").unwrap() - 1;
    let mut analysis =
        TransientAnalysis::new(1.0, 1.0).with_method(IntegrationMethod::BackwardEuler);
    // Allow the full PWL ramp in one trial. Otherwise the source change
    // limit would select a half-step before the Newton retry is exercised.
    analysis.timestep_controller.reltol = 1.0;
    analysis.timestep_controller.min_timestep = 1.0;
    let failure = analysis.run(&circuit).unwrap_err().to_string();
    assert!(failure.contains("Convergence failed"), "{failure}");
    analysis.timestep_controller.min_timestep = 0.5;
    let trace = analysis.run(&circuit).unwrap();
    assert_eq!(trace.time_points, [0.0, 0.5, 1.0]);
    assert!((trace.voltages[1][out] - 1.0 / 6.0).abs() < 1e-10);
    assert!((trace.voltages[2][out] - 4.0 / 9.0).abs() < 1e-10);
}

#[test]
fn positive_feedback_keeps_the_previous_steps_switch_bias() {
    // Both on and off are self-consistent at zero input. A set pulse
    // selects the high state, which must persist after the input goes low.
    let circuit = parse_netlist(
        "V1 supply 0 5\nVset set 0 PWL(0 0 1 5 2 0)\nR1 set out 1k\n\
         S1 supply out out 0 SM\n.MODEL SM SW RON=1 ROFF=1Meg VT=2.5\n",
    )
    .unwrap();
    let out = circuit.get_node_index("out").unwrap() - 1;
    let mut analysis = TransientAnalysis::new(2.0, 1.0);
    analysis.timestep_controller.min_timestep = 1.0;
    let trace = analysis.run(&circuit).unwrap();
    assert_eq!(trace.time_points, [0.0, 1.0, 2.0]);
    assert!((trace.voltages[2][out] - 5.0 * 1000.0 / 1001.0).abs() < 1e-8);
}

#[test]
fn inductor_current_is_integrated_once_per_accepted_nonlinear_step() {
    let circuit =
        parse_netlist("V1 in 0 1\nL1 in out 10m\nD1 out 0 DM\n.MODEL DM D IS=1e-14 N=1\n").unwrap();
    let out = circuit.get_node_index("out").unwrap() - 1;
    let mut analysis =
        TransientAnalysis::new(5e-4, 1e-4).with_method(IntegrationMethod::BackwardEuler);
    analysis.timestep_controller.min_timestep = 1e-4;
    analysis.timestep_controller.max_timestep = 1e-4;
    let trace = analysis.run(&circuit).unwrap();
    let mut inductor_current = 0.0;
    for (times, sample) in trace.time_points.windows(2).zip(&trace.voltages[1..]) {
        let v = sample[out];
        inductor_current += (times[1] - times[0]) * (1.0 - v) / 0.01;
        check_kcl(inductor_current - 1e-14 * (v / VT).exp_m1());
    }
}
