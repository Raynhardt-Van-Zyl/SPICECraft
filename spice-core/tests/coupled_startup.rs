use spice_core::{
    analysis::{TransientAnalysis, TransientStartup::UseInitialConditions as Uic},
    parser::parse_netlist,
    solver::IntegrationMethod::{BackwardEuler, Gear, Trapezoidal},
};
use std::ops::ControlFlow::{Break, Continue};

const RING: &str = "Vin in 0 1\nR1 in mid 200\nL1 mid out 1m\nC1 out 0 1n\n";

#[test]
fn first_step_refinement_preserves_polarity_and_later_histories() {
    let stop = 12e-6;
    for (method, bound) in [(Trapezoidal, 3e-6), (Gear, 9e-6), (BackwardEuler, 4e-3)] {
        for (pins, sign) in [("mid out", 1.), ("out mid", -1.)] {
            let circuit = parse_netlist(&RING.replace("mid out", pins)).unwrap();
            let out = circuit.get_node_index("out").unwrap() - 1;
            let analysis = TransientAnalysis::new(stop, 1e-6).with_method(method);
            let mut first = None;
            let mut previous = None;
            let mut peak = 0_f64;
            let mut visited = Vec::new();
            let status = analysis
                .visit_window(&circuit, 0., None, Uic, |point| {
                    let t = point.time;
                    assert!(previous.is_none_or(|old| old < t));
                    previous = Some(t);
                    if t > 0. {
                        first.get_or_insert(t);
                    }
                    let omega = (1e12_f64 - 1e10).sqrt();
                    let (sin, cos) = (omega * t).sin_cos();
                    let decay = (-1e5 * t).exp();
                    let expected = 1. - decay * (cos + 1e5 / omega * sin);
                    let amps = sign * decay * sin / (1e-3 * omega);
                    peak = peak.max((point.voltages[out] - expected).abs());
                    // Convert current error with the 1 kΩ characteristic impedance.
                    assert!((point.branch_currents["l1"] - amps).abs() * 1000. < 2. * bound);
                    visited.push((t, point.voltages[out], point.branch_currents["l1"]));
                    Ok(Continue(()))
                })
                .unwrap();
            assert_eq!(status, Continue(()));
            assert_eq!(previous, Some(stop));
            assert!(peak < bound, "{method:?} {peak}");
            // Begin directly at the accepted interval with identical bounds.
            // Any leaked history from failed trials would change this trace.
            let mut direct = analysis;
            direct.time_step = first.unwrap();
            assert!(direct.time_step <= 2e-9);
            let mut index = 0;
            let _ = direct
                .visit_window(&circuit, 0., None, Uic, |point| {
                    assert_eq!(
                        visited[index],
                        (point.time, point.voltages[out], point.branch_currents["l1"])
                    );
                    index += 1;
                    Ok(Continue(()))
                })
                .unwrap();
            assert_eq!(index, visited.len());
        }
    }
}

#[test]
fn a_charged_bypass_cannot_mask_the_changing_mode() {
    for bypass in [
        "",
        "Caux in 0 100u IC=1",
        "Vaux rail 0 12\nCaux rail 0 10u IC=12",
    ] {
        let circuit = parse_netlist(&format!("{RING}{bypass}")).unwrap();
        let out = circuit.get_node_index("out").unwrap() - 1;
        let trace = TransientAnalysis::new(12e-6, 1e-6)
            .run_window_with_startup(&circuit, 0., None, Uic)
            .unwrap();
        assert!(trace.time_points[1] <= 2e-9);
        let final_v = trace.voltages.last().unwrap()[out];
        assert!((final_v - 0.773759892).abs() < 3e-6, "{bypass} {final_v}");
    }
}

#[test]
fn respects_explicit_steps_and_never_publishes_private_half_steps() {
    let circuit = parse_netlist(RING).unwrap();
    for policy in 0..3 {
        let mut analysis = TransientAnalysis::new(2e-6, 1e-6);
        let max = match policy {
            0 => Some(1e-6),
            1 => {
                analysis.timestep_controller.min_timestep = 1e-6;
                analysis.timestep_controller.max_timestep = 1e-6;
                None
            }
            _ => {
                analysis.timestep_controller.grow_factor = 1.;
                None
            }
        };
        let trace = analysis
            .run_window_with_startup(&circuit, 0., max, Uic)
            .unwrap();
        assert_eq!(trace.time_points[1], 1e-6);
    }
    // A very slow shrink cannot reach the target before the retry limit.
    let mut slow = TransientAnalysis::new(12e-6, 1e-6);
    slow.timestep_controller.shrink_factor = 0.99;
    let mut times = Vec::new();
    let result = slow.visit_window(&circuit, 0., None, Uic, |p| {
        times.push(p.time);
        Ok(Continue(()))
    });
    assert!(result.unwrap_err().to_string().contains("32 retries"));
    assert_eq!(times, [0.]);
    let stopped = slow
        .visit_window(&circuit, 0., None, Uic, |_| Ok(Break(())))
        .unwrap();
    assert_eq!(stopped, Break(()));
}

#[test]
fn settled_or_unrepresentable_estimates_leave_the_ordinary_trial_intact() {
    for deck in [
        "V1 in 0 1\nC1 in 0 1n IC=1\nC2 in 0 1n IC=1",
        // C / (h/2) overflows for the probe. The actual step is finite.
        "I1 0 out 1\nR1 out 0 1\nC1 out 0 1e308\nC2 aux 0 1\nR2 aux 0 100",
    ] {
        let circuit = parse_netlist(deck).unwrap();
        let analysis = TransientAnalysis::new(1., 1.);
        let adaptive = analysis
            .run_window_with_startup(&circuit, 0., None, Uic)
            .unwrap();
        let explicit = analysis
            .run_window_with_startup(&circuit, 0., Some(1.), Uic)
            .unwrap();
        assert_eq!(adaptive.time_points, [0., 1.]);
        assert_eq!(adaptive.voltages, explicit.voltages);
    }
}

#[test]
fn microvolt_drive_preserves_the_normalized_waveform() {
    let circuit = parse_netlist(&RING.replacen("0 1\n", "0 1u\n", 1)).unwrap();
    let out = circuit.get_node_index("out").unwrap() - 1;
    let trace = TransientAnalysis::new(12e-6, 1e-6)
        .run_window_with_startup(&circuit, 0., None, Uic)
        .unwrap();
    let omega = (1e12_f64 - 1e10).sqrt();
    for (t, volts) in trace.time_points.iter().zip(trace.voltages) {
        let (sin, cos) = (omega * t).sin_cos();
        let expected = 1. - (-1e5 * t).exp() * (cos + 1e5 / omega * sin);
        assert!(
            (volts[out] * 1e6 - expected).abs() < 3e-6,
            "t={t}, {:?}",
            volts[out]
        );
    }
}

#[test]
fn negligible_curvature_allows_growth_after_startup() {
    // Two equal 1 F capacitors charged by 2 µA. At one second the
    // voltage is 1 µV, up to the negligible node shunt.
    let circuit = parse_netlist("I1 0 out 2u\nC1 out 0 1\nC2 out 0 1").unwrap();
    let trace = TransientAnalysis::new(1., 1e-3)
        .run_window_with_startup(&circuit, 0., None, Uic)
        .unwrap();
    assert_eq!(trace.time_points[1], 1e-3);
    assert!(trace.time_points.len() < 40, "{}", trace.time_points.len());
    assert!((trace.voltages.last().unwrap()[0] - 1e-6).abs() < 1e-16);
}

#[test]
fn hidden_startup_preserves_a_signed_initial_discharge() {
    // Two parallel capacitors each see the same 1 V despite reversed pins.
    let circuit = parse_netlist("R1 out 0 1k\nC1 out 0 0.4n IC=1\nC2 0 out 0.6n IC=-1").unwrap();
    let out = circuit.get_node_index("out").unwrap() - 1;
    let trace = TransientAnalysis::new(2e-6, 1e-6)
        .run_window_with_startup(&circuit, 1e-6, None, Uic)
        .unwrap();
    assert!(trace.time_points[0] >= 1e-6);
    assert_eq!(trace.time_points.last(), Some(&2e-6));
    for (t, v) in trace.time_points.iter().zip(trace.voltages) {
        assert!((v[out] - (-t / 1e-6).exp()).abs() < 2e-6);
    }
}
