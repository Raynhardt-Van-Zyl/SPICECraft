use super::*;
use crate::parser::parse_netlist;

#[test]
fn rejected_switch_trials_never_advance_the_sense_current_or_reach_visitors() {
    // A 1 V source ramps a 1 mH inductor at 1000 A/s. W1 senses the
    // inductor current at its grounded end. The drive also feeds a shunt.
    let circuit = parse_netlist(
        "Vs vdd 0 1\nVctrl g 0 1\nLgate g s 1m\nVsense s 0 0\nW1 vdd out Vsense SW1\n\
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
                assert!((current - p.branch_currents["vsense"]).abs() < 1e-14);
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
                Ok(if p.branch_currents["vsense"] > 0.5253e-3 {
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

#[test]
fn recovery_expires_even_if_other_events_keep_clipping_the_proposal() {
    let controller = TimestepController {
        reltol: 1e-12,
        ..TimestepController::default()
    };
    let minimum = controller.min_timestep;
    let first = minimum * 1e-6;
    let mut restart = SwitchRestart::new(0., first, &controller);
    // An unrelated clock keeps advancing by just one edge interval.
    for i in 1..SwitchRestart::MAX_STEPS {
        let dt = restart.next_step(i as f64 * first, first, minimum);
        assert!(dt >= first && dt < minimum);
    }
    assert_eq!(
        restart.next_step(SwitchRestart::MAX_STEPS as f64 * first, first, minimum),
        minimum
    );
}

#[test]
fn an_idle_auxiliary_network_does_not_force_a_restart_ramp_per_edge() {
    // Sixteen edges. Extending every restart exhausts the 100k step budget
    // on a longer train, even though neither storage element is driven.
    let circuit = parse_netlist(
        "Vs vdd 0 1\nVg g 0 PULSE(0 1 250n 0 0 500n 1u)\nS1 vdd out g 0 SW1\n\
         .model SW1 SW(RON=10 ROFF=1e12 VT=.5)\nR1 out 0 1k\n\
         Raux aux 0 1k\nCaux aux 0 100p\nLaux other 0 1m",
    )
    .unwrap();
    let trace = TransientAnalysis::new(8e-6, 10e-9)
        .run_window_with_startup(&circuit, 0., None, TransientStartup::OperatingPoint)
        .unwrap();
    assert!(trace.time_points.len() < 600);
    let out = circuit.get_node_index("out").unwrap() - 1;
    assert_eq!(
        trace
            .voltages
            .windows(2)
            .filter(|rows| (rows[0][out] > 0.5) != (rows[1][out] > 0.5))
            .count(),
        16
    );
}

#[test]
fn a_stationary_sample_does_not_silence_voltage_or_charge_history() {
    let mut history = ElementState::default().integration;
    history.accept_inductor("L1", 0., f64::MIN_POSITIVE);
    assert!(!history.passive_storage_unchanged());
    history.accept_inductor("L1", 0., 0.);
    assert!(history.passive_storage_unchanged());
    history.accept_capacitor(CapacitorKey::Discrete(1), 1., 1., 0.);
    history.accept_capacitor(CapacitorKey::Discrete(1), 1., 1., f64::MIN_POSITIVE);
    assert!(!history.passive_storage_unchanged());
    history.accept_capacitor(CapacitorKey::Discrete(1), 1., 1., f64::MIN_POSITIVE);
    assert!(history.passive_storage_unchanged());
    history.accept_charge(CapacitorKey::Diode(2), 1., 0., false);
    assert!(!history.passive_storage_unchanged());
}

#[test]
fn explicit_maximum_and_fixed_grid_resume_normally_after_the_short_euler_step() {
    let circuit = parse_netlist(
        "Vs vdd 0 1\nVg g 0 PWL(0 0 200n 1)\nS1 vdd out g 0 SW1\n\
         .model SW1 SW(RON=1 ROFF=1e12 VT=.525)\nR1 out 0 100k\nC1 out 0 1n",
    )
    .unwrap();
    let gate = circuit.get_node_index("g").unwrap() - 1;
    for maximum in [None, Some(2e-9)] {
        let mut analysis = TransientAnalysis::new(110e-9, 2e-9);
        if maximum.is_none() {
            analysis.timestep_controller.min_timestep = analysis.time_step;
            analysis.timestep_controller.max_timestep = analysis.time_step;
        }
        let trace = analysis
            .run_window_with_startup(&circuit, 0., maximum, TransientStartup::OperatingPoint)
            .unwrap();
        let i = trace.voltages.iter().position(|v| v[gate] > 0.525).unwrap();
        let times = &trace.time_points[i..];
        let minimum = analysis.timestep_controller.min_timestep;
        assert!(times[1] - times[0] < minimum);
        assert!((times[2] - times[1] - minimum).abs() < times[2] * f64::EPSILON);
    }
}
