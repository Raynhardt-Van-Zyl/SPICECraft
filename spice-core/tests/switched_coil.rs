//! A switch that opens a coil or charges a small capacitor starts a mode that
//! can be far shorter than the time step. Check runs with a maximum step.
use spice_core::{
    analysis::{TransientAnalysis, TransientStartup, TransientStepCounts},
    parser::parse_netlist,
    solver::IntegrationMethod,
};
use std::ops::ControlFlow;

const EDGE: f64 = 11e-6;

struct Sample {
    time: f64,
    voltage: f64,
}

struct Run {
    samples: Vec<Sample>,
    counts: TransientStepCounts,
}

fn run(
    deck: &str,
    node: &str,
    [step, stop]: [f64; 2],
    max_step: Option<f64>,
    startup: TransientStartup,
) -> Run {
    let circuit = parse_netlist(deck).unwrap();
    let node = circuit.get_node_index(node).unwrap() - 1;
    let mut counts = TransientStepCounts::default();
    let mut samples = Vec::new();
    let flow = TransientAnalysis::new(stop, step)
        .visit_window_with_counts(&circuit, 0., max_step, startup, &mut counts, |sample| {
            samples.push(Sample {
                time: sample.time,
                voltage: sample.voltages[node],
            });
            Ok(ControlFlow::Continue(()))
        })
        .unwrap();
    assert!(flow.is_continue());
    Run { samples, counts }
}

/// The gate crosses 5 V at 11 us in a slow ramp, so no source corner is near.
fn slow_gate(falling: bool) -> &'static str {
    if falling {
        "Vg g 0 PWL(0 10 10u 10 12u 0)"
    } else {
        "Vg g 0 PWL(0 0 10u 0 12u 10)"
    }
}

fn opened_coil() -> String {
    format!(
        "V1 in 0 24\n{}\nL1 in d 100u\nS1 d 0 g 0 SW1\n\
         .model SW1 SW(VT=5 RON=1 ROFF=1Meg)\n",
        slow_gate(true)
    )
}

#[test]
fn an_opened_coil_settles_without_ringing() {
    // The current of 24 A meets 1 MOhm, and L/R is 0.1 ns.
    for max_step in [10e-9, 100e-9, 1e-6] {
        let grid = [0.5e-6, 15e-6];
        let bias = TransientStartup::OperatingPoint;
        let run = run(&opened_coil(), "d", grid, Some(max_step), bias);
        let after = || run.samples.iter().filter(|s| s.time > EDGE + 1e-15);
        let peak = after().map(|s| s.voltage).fold(0., f64::max);
        assert!((peak / 24e6 - 1.).abs() < 1e-3, "{peak} V");
        // The trapezoidal formula reached -10 MV here. A step of 0.5 ns is five time
        // constants. Three estimated steps leave 0.04^3 of 24 MV, and the first
        // trapezoidal step after them multiplies this by -0.43.
        let lowest = after().map(|s| s.voltage).fold(f64::INFINITY, f64::min);
        assert!(lowest > -700., "{lowest} V");
        for s in after().filter(|s| s.time > EDGE + 20e-9) {
            assert!((s.voltage - 24.).abs() < 1e-3, "{} V", s.voltage);
        }
    }
}

#[test]
fn a_secondary_takes_over_the_flux_of_an_opened_primary() {
    // The primary carries 24 A. M/L2 = 1.8 times that current goes on in the
    // secondary and decays with L2/R2 = 2.5 us.
    let deck = format!(
        "V1 in 0 24\n{}\nL1 in d 100u\nL2 s 0 25u\nK1 L1 L2 0.9\nR2 s 0 10\n\
         S1 d 0 g 0 SW1\n.model SW1 SW(VT=5 RON=1 ROFF=1Meg)\n",
        slow_gate(true)
    );
    let grid = [0.5e-6, 15e-6];
    let bias = TransientStartup::OperatingPoint;
    let run = run(&deck, "s", grid, Some(100e-9), bias);
    let mut checked = 0;
    for s in run.samples.iter().filter(|s| s.time > EDGE + 2e-9) {
        let expected = -432. * (-(s.time - EDGE) / 2.5e-6).exp();
        let error = s.voltage - expected;
        assert!(error.abs() < 0.05, "{error} V at {:e} s", s.time);
        checked += 1;
    }
    assert!(checked > 40);
}

#[test]
fn a_small_capacitor_does_not_charge_beyond_its_supply() {
    let deck = format!(
        "V1 in 0 1\n{}\nS1 in out g 0 SW1\nC1 out 0 100f\nR1 out 0 1k\n\
         .model SW1 SW(VT=5 RON=1 ROFF=1T)\n",
        slow_gate(false)
    );
    let grid = [0.5e-6, 15e-6];
    let bias = TransientStartup::OperatingPoint;
    let run = run(&deck, "out", grid, Some(100e-9), bias);
    let peak = run.samples.iter().map(|s| s.voltage).fold(0., f64::max);
    assert!((peak - 1000. / 1001.).abs() < 1e-6, "{peak} V");
}

const CONVERTER: &str = "V1 in 0 24\nVg g 0 PULSE(10 0 8u 1n 1n 1 2)\nL1 in d 100u\n\
     L2 s 0 100u\nK1 L1 L2 0.95\nS1 d 0 g 0 SW1\nD1 s out D1\nC1 out 0 47u\n\
     .model SW1 SW(VT=5 VH=0.1 RON=5m ROFF=1Meg)\n.model D1 D(IS=1m N=2 RS=5m)\n";

#[test]
fn the_diode_of_a_converter_blocks_when_the_switch_opens() {
    // ngspice 44.2 ends at 1.540 V. The output went on to 4.606 V here. Before the
    // switch opens, a maximum step of 0.5 us or more adds 5 mV.
    for (max_step, limit) in [
        (10e-9, 2e-3),
        (50e-9, 2e-3),
        (100e-9, 2e-3),
        (200e-9, 2e-3),
        (500e-9, 6e-3),
        (1e-6, 6e-3),
    ] {
        let uic = TransientStartup::UseInitialConditions;
        let run = run(CONVERTER, "out", [0.5e-6, 20e-6], Some(max_step), uic);
        let end = run.samples.last().unwrap().voltage;
        assert!((end - 1.540).abs() < limit, "{end} V with {max_step} s");
        // Ringing kept the run at its minimum step of 0.5 ns.
        let steps = run.counts.accepted as f64;
        assert!(steps < 20e-6 / max_step + 250., "{steps} steps");
    }
}

#[test]
fn a_fixed_grid_settles_too() {
    let uic = TransientStartup::UseInitialConditions;
    // TSTEP/1000 is not below the maximum step.
    let step = 20e-9;
    let run = run(CONVERTER, "out", [20e-6, 20e-6], Some(step), uic);
    let end = run.samples.last().unwrap().voltage;
    assert!((end - 1.540).abs() < 2e-3, "{end} V");
    let after = run.samples.iter().filter(|s| s.time > 8.001e-6 + 1e-12);
    assert!(after.count() <= 601);
}

#[test]
fn a_fixed_grid_damps_an_opened_coil() {
    let bias = TransientStartup::OperatingPoint;
    let run = run(&opened_coil(), "d", [15e-6, 15e-6], Some(10e-9), bias);
    // One step is a hundred time constants and leaves a part of 1.5e-5.
    for s in run.samples.iter().filter(|s| s.time > EDGE + 25e-9) {
        assert!((s.voltage - 24.).abs() < 0.01, "{} V", s.voltage);
    }
}

#[test]
fn a_sine_that_limits_the_steps_does_not_damp_a_tank() {
    // The switch closes at 20 us. The sine keeps the steps below TSTEP/1000.
    let deck = "V1 in 0 SIN(0 1 50k)\nVg g 0 PULSE(0 10 20u 10n 10n 1 2)\nS1 in d g 0 SW1\n\
        L1 d x 1m\nC1 x o 10.1321n\nR1 o 0 5\n.model SW1 SW(VT=5 RON=0.1 ROFF=1Meg)\n";
    let uic = TransientStartup::UseInitialConditions;
    let run = run(deck, "o", [1e-3, 1e-3], Some(1e-6), uic);
    // At resonance the current grows to 1 V / 5.1 Ohm with 2L/R = 392 us.
    let expected = |time: f64| 5. / 5.1 * -(-(time - 20e-6) / 392e-6).exp_m1();
    let last = run.samples.iter().filter(|s| s.time > 0.98e-3);
    let peak = last.map(|s| s.voltage).fold(0., f64::max);
    assert!((peak / expected(0.985e-3) - 1.).abs() < 0.01, "{peak} V");
    assert!(run.counts.corner_solves < 100, "{:?}", run.counts);
}

/// A switch changes 200 times in 1 ms beside a tank of 100 kHz.
const TANK: &str = "Vs s 0 1\nL1 a 0 100u ic=1\nC1 a 0 25.33n\nR1 a 0 100k\n\
    Vg g 0 PULSE(0 10 0 100n 100n 4u 10u)\nS1 s x g 0 SW1\nR2 x 0 1k\nC2 x 0 1n\n\
    .model SW1 SW(VT=5 RON=1 ROFF=1Meg)\n";

#[test]
fn a_switch_on_a_fixed_grid_does_not_damp_a_tank_beside_it() {
    // 1 A in 100 uH and 25.33 nF, which decays with 2RC.
    let expected = 62.832 * (-0.95e-3_f64 / 5.066e-3).exp();
    // With 0.32 us, the steps after the source corners take a part already.
    for (step, least) in [(0.1e-6, 0.985), (0.32e-6, 0.8)] {
        let uic = TransientStartup::UseInitialConditions;
        let peak = |run: &Run| {
            let last = run.samples.iter().filter(|s| s.time > 0.95e-3);
            last.map(|s| s.voltage).fold(0., f64::max) / expected
        };
        let deck = run(TANK, "a", [1000. * step, 1e-3], Some(step), uic);
        assert!((least..1.01).contains(&peak(&deck)), "{}", peak(&deck));

        let circuit = parse_netlist(TANK).unwrap();
        let node = circuit.get_node_index("a").unwrap() - 1;
        let mut analysis = TransientAnalysis::new(1e-3, step);
        analysis.timestep_controller.min_timestep = step;
        analysis.timestep_controller.max_timestep = step;
        let trace = analysis
            .run_window_with_startup(&circuit, 0., None, uic)
            .unwrap();
        let samples = trace.time_points.iter().zip(&trace.voltages);
        let last = samples.filter(|(t, _)| **t > 0.95e-3).map(|(_, v)| v[node]);
        let peak = last.fold(0., f64::max) / expected;
        assert!((least..1.01).contains(&peak), "{peak}");
    }
}

#[test]
fn a_switching_instant_adds_no_steps() {
    let deck = "V1 in 0 24\nVg g 0 PULSE(0 10 0 20n 20n 4u 10u)\nS1 in d g 0 SW1\n\
        D1 0 d D1\nL1 d out 100u\nC1 out 0 22u\nR1 out 0 5\n\
        .model SW1 SW(VT=5 VH=0.5 RON=50m ROFF=1Meg)\n.model D1 D(IS=1n RS=10m)\n";
    let bias = TransientStartup::OperatingPoint;
    let run = run(deck, "out", [10e-6, 400e-6], Some(1e-6), bias);
    // It took 8,645 steps before the estimates came. A run of 1,000 periods has
    // to stay below the limit of 100,000.
    assert!(run.counts.accepted < 8_900, "{:?}", run.counts);
    // The source corners need 954 of the solves, and each of 80 instants 21 here.
    assert!(run.counts.corner_solves < 2_800, "{:?}", run.counts);
}

#[test]
fn a_step_settles_to_the_rounding_of_its_coil_voltages() {
    // At 28 us and 68 us, terms of L*I/h near 1e8 V moved the switch node by
    // some nanovolts in every trial of a step of 1 ps, and the run stopped.
    let deck = CONVERTER.replace("PULSE(10 0 8u 1n 1n 1 2)", "PULSE(0 10 0 1n 1n 8u 20u)")
        + "R1 out 0 10\n";
    let uic = TransientStartup::UseInitialConditions;
    let run = run(&deck, "out", [0.5e-6, 90e-6], None, uic);
    let last = run.samples.last().unwrap();
    assert_eq!(last.time, 90e-6);
    // ngspice 44.2
    assert!((last.voltage - 6.146695).abs() < 1e-4, "{} V", last.voltage);
}

#[test]
fn gear_and_backward_euler_settle_without_estimated_rates() {
    let circuit = parse_netlist(CONVERTER).unwrap();
    let out = circuit.get_node_index("out").unwrap() - 1;
    // The error of backward Euler falls with the step: 1.5406 V with 5 ns.
    for (method, limit) in [
        (IntegrationMethod::Gear, 2e-3),
        (IntegrationMethod::BackwardEuler, 1e-2),
    ] {
        for max_step in [20e-9, 100e-9] {
            let uic = TransientStartup::UseInitialConditions;
            let trace = TransientAnalysis::new(20e-6, 0.5e-6)
                .with_method(method)
                .run_window_with_startup(&circuit, 0., Some(max_step), uic)
                .unwrap();
            let end = trace.voltages.last().unwrap()[out];
            assert!((end - 1.540).abs() < limit, "{method:?} {end} V");
        }
    }
}
