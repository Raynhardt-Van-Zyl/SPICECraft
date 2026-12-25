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

/// The times from the first sample on which the switch at 105 ns conducts.
fn times_after_closing(
    analysis: &TransientAnalysis,
    maximum: Option<f64>,
    storage: &str,
) -> Vec<f64> {
    let circuit = parse_netlist(&format!(
        "Vs vdd 0 1\nVg g 0 PWL(0 0 200n 1)\nS1 vdd out g 0 SW1\n\
         .model SW1 SW(RON=1 ROFF=1e12 VT=.525)\nR1 out 0 100k\n{storage}",
    ))
    .unwrap();
    let gate = circuit.get_node_index("g").unwrap() - 1;
    let trace = analysis
        .run_window_with_startup(&circuit, 0., maximum, TransientStartup::OperatingPoint)
        .unwrap();
    let i = trace.voltages.iter().position(|v| v[gate] > 0.525).unwrap();
    trace.time_points[i..].to_vec()
}

const LOAD: &str = "C1 out 0 1n";

#[test]
fn a_fixed_grid_resumes_normally_after_the_short_euler_step() {
    let mut analysis = TransientAnalysis::new(110e-9, 2e-9);
    analysis.timestep_controller.min_timestep = analysis.time_step;
    analysis.timestep_controller.max_timestep = analysis.time_step;
    let times = times_after_closing(&analysis, None, LOAD);
    assert!(times[1] - times[0] < 2e-9);
    assert!((times[2] - times[1] - 2e-9).abs() < times[2] * f64::EPSILON);
}

#[test]
fn steps_after_a_switch_double_up_to_the_minimum_in_a_run_with_a_maximum() {
    let analysis = TransientAnalysis::new(110e-9, 2e-9);
    let minimum = analysis.timestep_controller.min_timestep;
    let times = times_after_closing(&analysis, Some(2e-9), LOAD);
    let steps: Vec<_> = times.windows(2).map(|w| w[1] - w[0]).collect();
    let rounding = 2. * times[0] * f64::EPSILON;
    let ramp = steps
        .iter()
        .take_while(|&&h| h < minimum - rounding)
        .count();
    assert!((8..=16).contains(&ramp), "{ramp}");
    for pair in steps[..ramp].windows(2) {
        assert!((pair[1] - 2. * pair[0]).abs() <= 2. * rounding, "{pair:?}");
    }
    assert!((steps[ramp] - minimum).abs() <= rounding);
}

#[test]
fn only_a_trapezoidal_run_with_driven_storage_needs_the_growing_steps() {
    let idle = "Caux aux 0 1n\nRaux aux 0 1k";
    for (method, storage) in [
        (IntegrationMethod::Trapezoidal, idle),
        (IntegrationMethod::BackwardEuler, LOAD),
        (IntegrationMethod::Gear, LOAD),
    ] {
        let analysis = TransientAnalysis::new(110e-9, 2e-9).with_method(method);
        let minimum = analysis.timestep_controller.min_timestep;
        let times = times_after_closing(&analysis, Some(2e-9), storage);
        assert!(times[1] - times[0] < minimum);
        let next = times[2] - times[1];
        assert!((next - minimum).abs() < times[2] * f64::EPSILON, "{next}");
    }
}

#[test]
fn the_estimates_follow_the_first_euler_step_of_normal_length() {
    let circuit = parse_netlist(
        "Vs vdd 0 1\nVg g 0 PWL(0 0 200n 1)\nS1 vdd out g 0 SW1\n\
         .model SW1 SW(RON=1 ROFF=1e12 VT=.525)\nR1 out 0 100k\nC1 out 0 1n",
    )
    .unwrap();
    let gate = circuit.get_node_index("g").unwrap() - 1;
    // The rounding of the time makes some steps a little shorter than the grid.
    for step in [0.7e-9, 1.1e-9, 1.3e-9, 2e-9, 2.3e-9, 3e-9] {
        // The switching instant, a short and a normal Euler step, then the rest.
        for (samples, solves) in [(3, 0), (4, 2), (5, 4), (6, 6), (9, 6)] {
            let mut analysis = TransientAnalysis::new(200e-9, step);
            analysis.timestep_controller.min_timestep = step;
            analysis.timestep_controller.max_timestep = step;
            let mut counts = TransientStepCounts::default();
            let mut after = 0;
            let flow = analysis
                .visit_window_with_counts(
                    &circuit,
                    0.,
                    None,
                    TransientStartup::OperatingPoint,
                    &mut counts,
                    |sample| {
                        after += usize::from(sample.voltages[gate] > 0.525);
                        Ok(if after == samples {
                            ControlFlow::Break(())
                        } else {
                            ControlFlow::Continue(())
                        })
                    },
                )
                .unwrap();
            assert!(flow.is_break());
            assert_eq!(counts.corner_solves, solves, "{step} s, {samples} samples");
        }
    }
}

#[test]
fn a_run_without_a_maximum_keeps_its_own_short_steps() {
    let circuit = parse_netlist(
        "Vs vdd 0 1\nVg g 0 PWL(0 0 200n 1)\nS1 vdd out g 0 SW1\n\
         .model SW1 SW(RON=1 ROFF=1e12 VT=.525)\nR1 out 0 100k\nC1 out 0 1n",
    )
    .unwrap();
    // The run ends before the source corner at 200 ns.
    let solves = |maximum: Option<f64>| {
        let mut counts = TransientStepCounts::default();
        let flow = TransientAnalysis::new(150e-9, 2e-9)
            .visit_window_with_counts(
                &circuit,
                0.,
                maximum,
                TransientStartup::OperatingPoint,
                &mut counts,
                |_| Ok(ControlFlow::Continue(())),
            )
            .unwrap();
        assert!(flow.is_continue());
        counts.corner_solves
    };
    assert_eq!(solves(None), 0);
    assert_eq!(solves(Some(2e-9)), 6);
}
