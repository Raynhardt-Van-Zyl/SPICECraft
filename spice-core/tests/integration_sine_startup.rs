use spice_core::{
    analysis::{
        TransientAnalysis,
        TransientStartup::{OperatingPoint, UseInitialConditions as Uic},
    },
    parser::parse_netlist,
    solver::IntegrationMethod::{BackwardEuler, Gear, Trapezoidal},
};
use std::{f64::consts::TAU, ops::ControlFlow::Continue};

const OMEGA: f64 = 1e6;
const RLC: &str = "R1 in mid 200\nL1 mid out 1m\nC1 out 0 1n";
const SINE: &str = "Vin in 0 SIN(0 1 159154.94309189534)";

#[test]
fn resonant_voltage_and_current_follow_the_closed_form() {
    let circuit = parse_netlist(&format!("{SINE}\n{RLC}")).unwrap();
    let out = circuit.get_node_index("out").unwrap() - 1;
    for (method, limit) in [(Trapezoidal, 3e-6), (Gear, 1e-5), (BackwardEuler, 8e-3)] {
        let run = TransientAnalysis::new(12e-6, 1e-6).with_method(method);
        let mut stop = 0.;
        let mut worst = 0_f64;
        let status = run
            .visit_window(&circuit, 0., None, Uic, |point| {
                // For u = ωt the response is -5 cos(u) plus the free mode
                // giving zero charge and current at startup. I(L1) = C dV/dt.
                let u = OMEGA * point.time;
                let rate = 0.99_f64.sqrt();
                let (sin, cos) = (rate * u).sin_cos();
                let decay = (-0.1 * u).exp();
                let voltage = 5. * (decay * (cos + 0.1 * sin / rate) - u.cos());
                let current = 5e-3 * (u.sin() - decay * sin / rate);
                worst = worst.max((point.voltages[out] - voltage).abs());
                worst = worst.max(1e3 * (point.branch_currents["l1"] - current).abs());
                stop = point.time;
                Ok(Continue(()))
            })
            .unwrap();
        assert_eq!(status, Continue(()));
        assert_eq!(stop, 12e-6);
        assert!(worst < limit, "{method:?} peak error {worst}");
    }
}

#[test]
fn a_short_window_does_not_force_unresolvable_first_steps() {
    // A 1 as starter would lose significant digits in the tiny difference
    // from the 1 V offset. The source current should be -C dV/dt.
    let circuit = parse_netlist("V1 out 0 SIN(1 1 1k)\nC1 out 0 1u").unwrap();
    let stop = 1e-15;
    let status = TransientAnalysis::new(stop, 100e-6)
        .visit_window(&circuit, 0., None, OperatingPoint, |point| {
            if point.time > 0. {
                assert_eq!(point.time, stop);
                let current = point.branch_currents["v1"];
                let expected = -TAU * 1e-3;
                assert!((current - expected).abs() <= 1e-3 * expected.abs());
            }
            Ok(Continue(()))
        })
        .unwrap();
    assert_eq!(status, Continue(()));

    // Even with no offset, a smaller step can underflow the drive area.
    let circuit = parse_netlist("I1 0 out SIN(0 1m 1k)\nC1 out 0 1n").unwrap();
    let trace = TransientAnalysis::new(1e-162, 100e-6)
        .run_window_with_startup(&circuit, 0., None, Uic)
        .unwrap();
    assert_eq!(trace.time_points, [0., 1e-162]);
}

#[test]
fn a_short_rising_lobe_integrates_both_current_polarities() {
    // The default controller minimum is longer than the entire 30 ns run.
    // Integrating the linear rise with one Euler step doubles its area.
    for sign in [-1., 1.] {
        let circuit = parse_netlist(&format!("I1 0 out SIN(0 {sign}m 1k)\nC1 out 0 1n")).unwrap();
        let stop = 30e-9;
        let trace = TransientAnalysis::new(stop, 100e-6)
            .run_window_with_startup(&circuit, 0., None, Uic)
            .unwrap();
        let omega = TAU * 1e3;
        let expected = sign * 1e6 * 2. * (omega * stop / 2.).sin().powi(2) / omega;
        let actual = trace.voltages.last().unwrap()[0];
        assert!(
            (actual - expected).abs() <= 1e-3 * expected.abs(),
            "{actual} vs {expected}"
        );
    }
}

#[test]
fn supplied_intervals_and_inactive_drives_keep_their_startup_grid() {
    let first = |source: &str, run: TransientAnalysis, max| {
        let circuit = parse_netlist(&format!("{source}\n{RLC}")).unwrap();
        run.run_window_with_startup(&circuit, 0., max, Uic)
            .unwrap()
            .time_points[1]
    };
    let run = || TransientAnalysis::new(1e-6, 50e-9);
    assert_eq!(first(SINE, run(), Some(40e-9)), 40e-9);
    let mut fixed = run();
    fixed.timestep_controller.min_timestep = 50e-9;
    fixed.timestep_controller.max_timestep = 50e-9;
    assert_eq!(first(SINE, fixed, None), 50e-9);
    let mut disabled = run();
    disabled.timestep_controller.grow_factor = 1.;
    assert_eq!(first(SINE, disabled, None), 50e-9);
    for source in [
        "Vin in 0 SIN(1 0 1G)",
        "Vin in 0 SIN(1 1e-30 1k)",
        "Vin in 0 SIN(0 1 0 0 0 90)",
        "Vin in 0 SIN(0 1 1Meg 100n)",
    ] {
        assert_eq!(first(source, run(), None), 50e-9);
    }
}

#[test]
fn gate_charge_is_resolved_at_the_drain_voltage_peak() {
    // Near the sine maximum a small change in Vd can conceal a large
    // interpolation error in the induced gate voltage.
    let circuit = parse_netlist(
        "Vd d 0 SIN(0 2 500k)\nRg g 0 10g\nJ1 d g 0 JM AREA=1.5 M=2\n\
         .MODEL JM NJF(IS=1e-19 CGS=10p CGD=5p PB=0.8 FC=0.4)",
    )
    .unwrap();
    let gate = circuit.get_node_index("g").unwrap() - 1;
    let trace = TransientAnalysis::new(1e-6, 1e-9).run(&circuit).unwrap();
    let peak = trace.time_points.iter().position(|&t| t == 500e-9).unwrap();
    let vg = trace.voltages[peak][gate];
    // With the gate nearly floating, Qgs + Qgd stays close to zero.
    // Above FC*PB = 0.32 V use the forward tangent for the GS junction.
    let excess = vg - 0.32;
    assert!(excess > 0.);
    let gs = 1.6 * (1. - 0.6_f64.sqrt()) + excess * (1. + excess / 1.92) / 0.6_f64.sqrt();
    let gd = 1.6 * (1. - (1. - (vg - 2.) / 0.8).sqrt());
    assert!((30e-12 * gs + 15e-12 * gd).abs() < 0.1e-15, "{vg}");
}

#[test]
fn adaptive_extrema_follow_signed_frequency_and_phase() {
    for (frequency, first, sign) in [(1000, 1. / 6., 1.), (-1000, 1. / 3., -1.)] {
        let circuit =
            parse_netlist(&format!("V1 in 0 SIN(0 1u {frequency} 0 0 30)\nC1 in 0 1n")).unwrap();
        let trace = TransientAnalysis::new(1e-3, 10e-6).run(&circuit).unwrap();
        for (turn, expected) in [(first, sign), (first + 0.5, -sign)] {
            let time = turn * 1e-3;
            let index = trace
                .time_points
                .iter()
                .position(|&t| (t - time).abs() < 1e-18)
                .unwrap_or_else(|| panic!("missing peak at {time} for {frequency} Hz"));
            assert!((trace.voltages[index][0] - expected * 1e-6).abs() < 1e-15);
        }
    }
}

#[test]
fn extrema_leave_explicit_grids_and_resolved_intervals_alone() {
    let circuit = parse_netlist("V1 in 0 SIN(0 1u 1k)\nC1 in 0 1n").unwrap();
    // The 250 µs extremum falls strictly between two 11 µs grid points.
    for explicit_max in [true, false] {
        let mut run = TransientAnalysis::new(300e-6, 11e-6);
        let max = if explicit_max {
            Some(11e-6)
        } else {
            run.timestep_controller.min_timestep = 11e-6;
            run.timestep_controller.max_timestep = 11e-6;
            None
        };
        let trace = run.run_window(&circuit, 0., max).unwrap();
        assert_eq!(trace.time_points.len(), 29);
        for (i, &t) in trace.time_points.iter().take(28).enumerate() {
            assert!((t - i as f64 * 11e-6).abs() < 1e-18);
        }
    }

    // On a fine adaptive grid the interpolation bound at the peak is
    // below reltol². Keep the regular 2 µs interval spanning that peak.
    let mut run = TransientAnalysis::new(300e-6, 10e-6);
    run.timestep_controller.reltol = 1e-2;
    run.timestep_controller.max_timestep = 2e-6;
    let times = run.run(&circuit).unwrap().time_points;
    let right = times.partition_point(|&time| time < 250e-6);
    assert!((times[right] - times[right - 1] - 2e-6).abs() < 1e-18);
}
