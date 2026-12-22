use super::*;
use crate::parser::parse_netlist;

#[test]
fn rejected_switch_trials_never_advance_the_sense_current_or_reach_visitors() {
    // A 1 V source ramps a 1 mH inductor at 1000 A/s. W1 senses
    // the source current with reversed sign, including the node shunt.
    let circuit = parse_netlist(
        "Vs vdd 0 1\nVctrl g 0 1\nLgate g 0 1m\nW1 vdd out Vctrl SW1\n\
         .model SW1 CSW(RON=1 ROFF=1e12 IT=.5253m)\nR1 out 0 100k\nC1 out 0 1n",
    )
    .unwrap();
    let out = circuit.get_node_index("out").unwrap() - 1;
    let analysis = TransientAnalysis::new(525.31e-9, 2e-9);
    let mut counts = TransientStepCounts::default();
    let mut samples = Vec::new();
    let flow = analysis
        .visit_window_with_counts(
            &circuit,
            0.,
            None,
            TransientStartup::UseInitialConditions,
            &mut counts,
            |p| {
                let current = p.branch_currents["lgate"];
                assert!((current - 1e3 * p.time).abs() < 1e-14);
                assert!((current + p.branch_currents["vctrl"] + 1e-12).abs() < 1e-14);
                samples.push((p.time, p.voltages[out]));
                Ok(ControlFlow::Continue(()))
            },
        )
        .unwrap();
    assert!(flow.is_continue());
    assert!(counts.rejected() > 0);
    assert_eq!(counts.startup_rejections, 0);
    assert_eq!(samples.len(), counts.accepted + 1);
    assert!(samples.windows(2).all(|w| w[0].0 < w[1].0));
    let &(stop, voltage) = samples.last().unwrap();
    assert_eq!(stop, analysis.stop_time);
    // The load has charged for only 10 ps of its ~1 ns time constant.
    assert!((voltage + (-0.01_f64).exp_m1()).abs() < 5e-6);

    // Cancelling at the first on-state must see exactly the same
    // prefix, even though later times were tried during bisection.
    let mut cursor = 0;
    let flow = analysis
        .visit_window_with_counts(
            &circuit,
            0.,
            None,
            TransientStartup::UseInitialConditions,
            &mut counts,
            |p| {
                assert_eq!((p.time, p.voltages[out]), samples[cursor]);
                cursor += 1;
                Ok(if p.branch_currents["vctrl"] < -0.5253e-3 {
                    ControlFlow::Break(())
                } else {
                    ControlFlow::Continue(())
                })
            },
        )
        .unwrap();
    assert!(flow.is_break());
    assert!(cursor < samples.len());
    assert_eq!(counts.accepted + 1, cursor);
    assert!(counts.rejected() > 0);
}

#[test]
fn a_short_gate_ramp_sets_the_bracket_scale_even_on_a_coarse_grid() {
    // Only the last 0.5 fs of this 500 fs ramp conducts. TSTEP alone
    // would give a 1 ps resolution and treat the whole ramp as on.
    let circuit = parse_netlist(
        "Vs vdd 0 1\nVg g 0 PWL(0 0 1u 0 1.0000005u 1)\nS1 vdd out g 0 SW1\n\
         .model SW1 SW(RON=1 ROFF=1e12 VT=.999)\nR1 out 0 100k\nC1 out 0 1p",
    )
    .unwrap();
    let out = circuit.get_node_index("out").unwrap();
    let stop = 1.0000005e-6;
    let trace = TransientAnalysis::new(stop, 1e-6)
        .run_window_with_startup(&circuit, 1e-6, None, TransientStartup::OperatingPoint)
        .unwrap();
    let saved = trace.node_voltage(out);
    assert_eq!(saved[0].0, 1e-6);
    let &(time, voltage) = saved.last().unwrap();
    assert_eq!(time, stop);
    let load = 1e-5 + 1e-12;
    let v0 = 1. / (1. + 1e12 * load);
    let expected = v0 - (1. / (1. + load) - v0) * (-0.5e-3_f64 * (1. + load)).exp_m1();
    assert!((voltage - expected).abs() < 1e-6, "{voltage}");
}

#[test]
fn the_clock_keeps_advancing_after_a_one_spacing_switch_and_euler_restart() {
    let edge = 1.0_f64;
    let stop = edge + 5. * f64::EPSILON;
    let circuit = parse_netlist(&format!(
        "Vs vdd 0 1\nVg g 0 PWL(0 0 {} 0 1 1)\nS1 vdd out g 0 SW1\n\
         .model SW1 SW(RON=1 ROFF=1e12 VT=.999)\nR1 out 0 100k\nC1 out 0 1f",
        edge.next_down()
    ))
    .unwrap();
    let mut analysis = TransientAnalysis::new(stop, 1.);
    analysis.timestep_controller.min_timestep = f64::from_bits(1);
    let trace = analysis
        .run_window_with_startup(&circuit, edge, Some(1.), TransientStartup::OperatingPoint)
        .unwrap();
    assert_eq!(trace.time_points.len(), 6);
    assert_eq!(trace.time_points[0], edge);
    assert_eq!(trace.time_points.last(), Some(&stop));
    assert!(trace.time_points.windows(2).all(|w| w[0].next_up() == w[1]));
}
