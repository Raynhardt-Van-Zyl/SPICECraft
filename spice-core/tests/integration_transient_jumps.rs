use spice_core::{
    analysis::{TransientAnalysis, TransientResult, TransientStartup},
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    parser::parse_netlist,
    solver::IntegrationMethod,
};

fn at(trace: &TransientResult, target: f64) -> usize {
    trace
        .time_points
        .iter()
        .position(|&t| t == target)
        .unwrap_or_else(|| panic!("no sample at {target:e} s"))
}

#[test]
fn an_ideal_pulse_does_not_precharge_a_diode_clamp() {
    // After 100 us of inactivity the adaptive step has grown from 50 ns
    // to 5 us. Applying the high level over the last step before the
    // switch used to charge the 10 nF capacitor to 480 mV at the edge.
    let circuit = parse_netlist(
        "V1 in 0 PULSE(0 5 100u 0 0 10u 500u)\nR1 in out 1k\n\
         C1 out 0 10n\nD1 out 0 DM\n.MODEL DM D(IS=1e-14 N=1)\n",
    )
    .unwrap();
    let input = circuit.get_node_index("in").unwrap() - 1;
    let out = circuit.get_node_index("out").unwrap() - 1;
    let trace = TransientAnalysis::new(110e-6, 50e-9).run(&circuit).unwrap();
    let rise = at(&trace, 100e-6);
    let fall = at(&trace, 110e-6);
    for (index, before, after) in [(rise, 0.0, 5.0), (fall, 5.0, 0.0)] {
        assert_eq!(trace.voltages[index - 1][input], before);
        assert_eq!(trace.voltages[index][input], after);
        assert!((trace.voltages[index][out] - trace.voltages[index - 1][out]).abs() < 5e-8);
    }
    assert!(trace.voltages[rise][out].abs() < 5e-8);
    assert!((trace.voltages[fall][out] - 0.692888).abs() < 1e-6);
    // At 100 ns after turn-on the diode current is still negligible.
    let sample = trace.time_points.partition_point(|&t| t < 100.1e-6);
    let elapsed = trace.time_points[sample] - 100e-6;
    let expected = -5.0 * (-elapsed / 10e-6).exp_m1();
    assert!((trace.voltages[sample][out] - expected).abs() < 1e-7);
}

#[test]
fn repeated_ideal_current_pulses_deliver_only_their_specified_charge() {
    let circuit = parse_netlist("I1 0 out PULSE(0 1m 100u 0 0 10u 50u)\nC1 out 0 1u\n").unwrap();
    for method in [
        IntegrationMethod::BackwardEuler,
        IntegrationMethod::Trapezoidal,
        IntegrationMethod::Gear,
    ] {
        let trace = TransientAnalysis::new(245e-6, 5e-6)
            .with_method(method)
            .run(&circuit)
            .unwrap();
        // Each 1 mA × 10 us pulse deposits 10 nC on the 1 uF capacitor.
        for cycle in 0..3 {
            for (edge, pulses) in [(100e-6, cycle), (110e-6, cycle + 1)] {
                let t = edge + f64::from(cycle) * 50e-6;
                let voltage = trace.voltages[at(&trace, t)][0];
                let expected = f64::from(pulses) * 0.01;
                assert!(
                    (voltage - expected).abs() < 1e-8,
                    "{method:?} at {t}: {voltage} vs {expected}"
                );
            }
        }
    }
}

#[test]
fn a_delayed_cosine_preserves_the_current_established_before_oscillation() {
    let circuit =
        parse_netlist("V1 in 0 SIN(0 1 1k 100u 0 90)\nL1 in out 10m\nR1 out 0 1k\n").unwrap();
    let input = circuit.get_node_index("in").unwrap() - 1;
    let out = circuit.get_node_index("out").unwrap() - 1;
    let trace = TransientAnalysis::new(102e-6, 50e-9)
        .run_window(&circuit, 0., Some(50e-9))
        .unwrap();
    let edge = at(&trace, 100e-6);
    assert_eq!(trace.voltages[edge - 1][input], 1.0);
    assert_eq!(trace.voltages[edge][input], 1.0);
    // With zero startup, 1 V drives the RL circuit throughout the delay.
    // At TD the resistor voltage is 1 - exp(-TD/tau). The cosine's
    // particular solution at that instant is 1 / (1 + (omega*tau)^2).
    let tau = 10e-6;
    let omega = std::f64::consts::TAU * 1e3;
    let gain = 1.0 / (1.0 + (omega * tau).powi(2));
    let initial = -(-100e-6 / tau).exp_m1();
    for (&t, v) in trace.time_points[edge..]
        .iter()
        .zip(&trace.voltages[edge..])
    {
        let elapsed = t - 100e-6;
        let (sin, cos) = (omega * elapsed).sin_cos();
        let expected = gain * (cos + omega * tau * sin) + (initial - gain) * (-elapsed / tau).exp();
        assert!(
            (v[out] - expected).abs() < 1e-7,
            "at {t}: {} vs {expected}",
            v[out]
        );
    }
}

#[test]
fn a_narrow_one_shot_keeps_its_charge_when_the_initial_step_exceeds_its_width() {
    // Width is 1/10,000 of the initial step. The sample before the falling
    // edge must be sized from the pulse width even if no later edge exists.
    let circuit = parse_netlist("I1 0 out PULSE(0 1m 100u 0 0 10n)\nC1 out 0 1n\n").unwrap();
    let trace = TransientAnalysis::new(105e-6, 100e-6)
        .run(&circuit)
        .unwrap();
    let voltage = trace.voltages.last().unwrap()[0];
    assert!((voltage - 0.01).abs() < 1e-8, "{voltage}");
}

#[test]
fn junction_storage_alone_preserves_continuity_at_an_ideal_edge() {
    let circuit = parse_netlist(
        "V1 in 0 PULSE(0 -100m 100u 0 0 10u 0)\nR1 in b 100k\n\
         Q1 0 b 0 QN\n.MODEL QN NPN(IS=1e-15 CJE=10p CJC=0)\n",
    )
    .unwrap();
    let trace = TransientAnalysis::new(110e-6, 50e-9).run(&circuit).unwrap();
    let base = circuit.get_node_index("b").unwrap() - 1;
    let input = circuit.get_node_index("in").unwrap() - 1;
    for (time, drive) in [(100e-6, -0.1), (110e-6, 0.)] {
        let edge = at(&trace, time);
        assert_eq!(trace.voltages[edge][input], drive);
        assert!((trace.voltages[edge][base] - trace.voltages[edge - 1][base]).abs() < 1e-8);
    }
    assert!(trace.voltages[at(&trace, 100e-6)][base].abs() < 1e-8);
    assert!((trace.voltages[at(&trace, 110e-6)][base] + 0.1).abs() < 1e-5);
}

/// Without storage, each edge used to be a ramp from the last sample before it.
#[test]
fn an_ideal_pulse_without_storage_has_no_ramp_before_its_edges() {
    let circuit = parse_netlist("V1 a 0 PULSE(0 1 1u 0 0 1u 10u)\nR1 a 0 1k\n").unwrap();
    let node = circuit.get_node_index("a").unwrap() - 1;
    for (step, count) in [(0.5e-6, 54), (0.3e-6, 0), (7e-6, 0)] {
        let trace = TransientAnalysis::new(40e-6, step).run(&circuit).unwrap();
        for cycle in 0..4 {
            for (edge, before) in [(1e-6, 0.), (2e-6, 1.)] {
                let index = trace
                    .time_points
                    .partition_point(|&t| t < edge + f64::from(cycle) * 10e-6 - 1e-15);
                let [left, right] = [index - 1, index].map(|i| trace.voltages[i][node]);
                assert_eq!([left, right], [before, 1. - before], "{step} {edge}");
                let gap = trace.time_points[index] - trace.time_points[index - 1];
                assert!(gap < 1.1e-12, "{gap}");
            }
        }
        if count > 0 {
            assert_eq!(trace.time_points.len(), count);
        }
    }
}

#[test]
fn measurements_between_the_samples_see_an_ideal_edge() {
    let deck = "V1 a 0 PULSE(0 1 1u 0 0 1u 10u)\nR1 a 0 1k\n.tran .5u 4u\n\
        .meas tran before FIND V(a) AT=.9u\n.meas tran inside FIND V(a) AT=1.9u\n\
        .meas tran width TRIG V(a) VAL=.5 RISE=1 TARG V(a) VAL=.5 FALL=1\n";
    let mut session = SimulationSession::from_netlist(deck).unwrap();
    let RunOutput::Measurements { results, .. } = session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected measurements");
    };
    assert_eq!(results.len(), 3);
    for (result, expected) in results.iter().zip([0., 1., 1e-6]) {
        assert!((result.value - expected).abs() < 1e-11, "{result:?}");
    }
}

/// The sample before an edge must not shift the grid after it. A corner of a
/// marker source in place of the edge gives the same times.
#[test]
fn the_grid_after_an_ideal_edge_is_the_one_after_a_corner() {
    for (edge, count) in [("5n", 1251), ("5.002n", 3126)] {
        let times = |source: &str| {
            let deck = format!("V1 a 0 {source}\nR1 a 0 1k\n");
            let mut analysis = TransientAnalysis::new(10e-9, 8e-12);
            analysis.timestep_controller.grow_factor = 1.;
            analysis
                .run(&parse_netlist(&deck).unwrap())
                .unwrap()
                .time_points
        };
        let corner = times(&format!("PWL(0 0 {edge} 0 1 0)"));
        assert_eq!(corner.len(), count, "{edge}");
        let mut jump = times(&format!("PULSE(0 1u {edge} 0 0 1 2)"));
        let index = jump.partition_point(|&t| t < 4.9999999e-9);
        let index = index + usize::from(edge != "5n");
        jump.remove(index);
        assert_eq!(jump, corner, "{edge}");
    }
}

#[test]
fn a_ramp_beside_an_ideal_edge_keeps_its_short_steps() {
    // The pulse is not connected to the diode. The step after an edge follows
    // from the change over the whole step before it, not over the last part.
    let circuit = parse_netlist(
        "V1 s 0 PULSE(0 1m 10u 0 0 10u 20u)\nR1 s 0 1k\nV2 x 0 PWL(0 0 100u 5)\n\
         R3 x o 1k\nD1 o 0 DM\n.model DM D(IS=1e-14)\n",
    )
    .unwrap();
    let out = circuit.get_node_index("o").unwrap() - 1;
    let result = TransientAnalysis::new(100e-6, 10e-6).run(&circuit).unwrap();
    let sample = result
        .time_points
        .partition_point(|&t| t < 15e-6 * (1. - 1e-12));
    assert!((result.time_points[sample] - 15e-6).abs() < 1e-18);
    // ngspice 44.2 gives 0.605146 V.
    let volts = result.voltages[sample][out];
    assert!((volts - 0.605151).abs() < 1e-5, "{volts}");
}

#[test]
fn a_switch_with_a_hold_band_still_restarts_after_an_ideal_edge() {
    let circuit = parse_netlist(
        "V1 c 0 PULSE(0 1m 0 0 .1u .5u 5u)\nR1 c 0 1k\nV2 a 0 1\nR2 a b 1k\nS1 b 0 c 0 SM\n\
         .model SM SW(VT=.3 VH=.2)\n",
    )
    .unwrap();
    let times = TransientAnalysis::new(10e-6, 0.5e-6)
        .run(&circuit)
        .unwrap()
        .time_points;
    let edge = times.partition_point(|&t| t < 5e-6 * (1. - 1e-12));
    assert!((times[edge] - 5e-6).abs() < 1e-18);
    assert!(times[edge] - times[edge - 1] < 1e-12);
    assert!(
        times[edge + 1] - times[edge] < 0.05e-6,
        "{:?}",
        &times[edge..]
    );
}

#[test]
fn an_edge_that_fails_after_its_sample_is_retried_from_the_step_before_it() {
    // Whether Newton's method converges at an edge depends on where it starts.
    // At one edge of each circuit it fails from the sample just before.
    let ttl = "Vcc vc 0 9\nVin i 0 PULSE(-1 9 1.3u 0 0 5u 10u)\nRb i b 1k\nR1 vc q 8200\n\
        Q1 x q b QN\nQ2 y x z QN\nR2 vc y 1800\nR3 z 0 1k\nQ3 o z 0 QN\nR4 vc p 130\n\
        Q4 p y w QN\nD1 w o D1\nRl o 0 3300\n.model QN NPN(IS=1e-14 BF=100)\n\
        .model D1 D(IS=1e-14)\n";
    let thyristor = "Vcc vc 0 5\nVin i 0 PULSE(-1 3 1.3u 0 0 3.1u 10u)\nRb i b 5600\n\
        Rl vc a 820\nQ1 b c1 a QP\nQ2 c1 b 0 QN\nRg b 0 1200\nRo a o 1\nRo2 o 0 100k\n\
        .model QN NPN(IS=1e-14 BF=50)\n.model QP PNP(IS=1e-14 BF=100)\n";
    // Before the first edge, while the input is high, and while it is low.
    // The thyristor keeps conducting.
    let cases = [
        (ttl, 500e-9, 5e-6, [7.60575, 0.01792, 7.60575]),
        (thyristor, 200e-9, 3.1e-6, [4.37423, 0.73596, 0.7348]),
    ];
    for (deck, step, width, levels) in cases {
        let circuit = parse_netlist(deck).unwrap();
        let out = circuit.get_node_index("o").unwrap() - 1;
        let result = TransientAnalysis::new(40e-6, step)
            .run_window_with_startup(&circuit, 0., None, TransientStartup::OperatingPoint)
            .unwrap();
        let times = &result.time_points;
        // No time appears twice and none goes back.
        assert!(times.windows(2).all(|pair| pair[0] < pair[1]), "{times:?}");
        for (&time, volts) in times.iter().zip(&result.voltages) {
            let rounding = 1e-15;
            let phase = (time - 1.3e-6 + rounding).rem_euclid(10e-6);
            let level = if time < 1.3e-6 - rounding {
                0
            } else if phase < width {
                1
            } else {
                2
            };
            let volts = volts[out];
            assert!((volts - levels[level]).abs() < 1e-4, "{time}: {volts}");
        }
        // At most the retried edge loses its sample.
        let edges = (0..4).flat_map(|i| [0.0, width].map(|w| 1.3e-6 + w + f64::from(i) * 10e-6));
        let missing = edges.filter(|edge| {
            let mut gaps = times.iter().map(|time| edge - time);
            !gaps.any(|gap| (1e-14..1e-11).contains(&gap))
        });
        assert!(missing.count() <= 1, "{times:?}");
        assert!((times.last().unwrap() - 40e-6).abs() < 1e-12);
    }
}
