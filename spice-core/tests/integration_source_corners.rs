//! Capacitor currents and inductor voltages jump where a source changes its
//! slope. Compare them with hand-derived values after every kind of corner.
use spice_core::{
    analysis::{TransientAnalysis, TransientStartup, TransientStepCounts},
    circuit::Circuit,
    parser::parse_netlist,
    solver::IntegrationMethod,
};
use std::{f64::consts::TAU, ops::ControlFlow};

const METHODS: [IntegrationMethod; 3] = [
    IntegrationMethod::Trapezoidal,
    IntegrationMethod::Gear,
    IntegrationMethod::BackwardEuler,
];

struct Sample {
    time: f64,
    /// Selected node voltage and the current of V1.
    voltage: f64,
    current: f64,
}

fn run(
    circuit: &Circuit,
    node: &str,
    [step, stop]: [f64; 2],
    max_step: Option<f64>,
    method: IntegrationMethod,
) -> (Vec<Sample>, TransientStepCounts) {
    let node = circuit.get_node_index(node).unwrap() - 1;
    let mut counts = TransientStepCounts::default();
    let mut samples = Vec::new();
    let flow = TransientAnalysis::new(stop, step)
        .with_method(method)
        .visit_window_with_counts(
            circuit,
            0.,
            max_step,
            TransientStartup::OperatingPoint,
            &mut counts,
            |sample| {
                samples.push(Sample {
                    time: sample.time,
                    voltage: sample.voltages[node],
                    current: sample.branch_currents.get("v1").copied().unwrap_or(0.),
                });
                Ok(ControlFlow::Continue(()))
            },
        )
        .unwrap();
    assert!(flow.is_continue());
    (samples, counts)
}

/// The slope on the left of `time` for straight segments through `points`.
fn slope(points: &[(f64, f64)], time: f64) -> f64 {
    // Corner times of the source and of the table can differ by rounding.
    let time = time * (1. - 1e-12);
    points
        .windows(2)
        .find(|w| w[0].0 < time && time <= w[1].0)
        .map_or(0., |w| (w[1].1 - w[0].1) / (w[1].0 - w[0].0))
}

#[test]
fn a_capacitor_across_a_ramped_source_carries_c_times_the_slope() {
    // Two cycles of PULSE(0 5 0 100n 100n 5u 10u).
    let cycle = [(0., 0.), (0.1, 5.), (5.1, 5.), (5.2, 0.)];
    let pulse: Vec<(f64, f64)> = [0., 10.]
        .iter()
        .flat_map(|start| cycle.map(|(t, v)| ((start + t) * 1e-6, v)))
        .collect();
    let staircase = [(0., 0.), (1e-6, 1.), (3e-6, 1.5), (6e-6, 1.5), (8e-6, -1.)];
    let pwl = "PWL(0 0 1u 1 3u 1.5 6u 1.5 8u -1)";
    for (source, points, stop) in [
        ("PULSE(0 5 0 100n 100n 5u 10u)", &pulse[..], 20e-6),
        (pwl, &staircase[..], 10e-6),
    ] {
        let circuit = parse_netlist(&format!("V1 a 0 {source}\nC1 a 0 1n\nR1 a 0 1k\n")).unwrap();
        for method in METHODS {
            for max_step in [None, Some(stop / 40.)] {
                let (samples, counts) = run(&circuit, "a", [0.1e-6, stop], max_step, method);
                assert!(samples.len() > 40);
                for s in &samples[1..] {
                    let exact = -1e-9 * slope(points, s.time) - s.voltage / 1e3;
                    assert!(
                        (s.current - exact).abs() < 1e-8,
                        "{method:?} {source}: {} A at {} s, expected {exact}",
                        s.current,
                        s.time
                    );
                }
                let private = method != IntegrationMethod::BackwardEuler;
                assert_eq!(counts.corner_solves > 0, private, "{counts:?}");
            }
        }
    }
}

#[test]
fn an_inductor_fed_by_a_ramped_current_settles_at_once() {
    let circuit = parse_netlist("I1 0 a PULSE(0 1 1u 1n 1n 1 2)\nL1 a b 1m\nR1 b 0 1\n").unwrap();
    for method in METHODS {
        let (samples, counts) = run(&circuit, "a", [1e-6, 100e-6], None, method);
        // The ramp induces 1 MV, so rounding alone leaves about 20 µV. The
        // plateau has the 1 V drop over R1.
        let last = samples.last().unwrap();
        assert!(
            (last.voltage - 1.).abs() < 1e-4,
            "{method:?}: {} V",
            last.voltage
        );
        // The node shunt gives up 1 uA at the end of the ramp. The first step
        // may show this as a few millionths of the ramp.
        for (n, s) in samples.iter().filter(|s| s.time > 1.0011e-6).enumerate() {
            let limit = if n == 0 { 12. } else { 1e-3 };
            assert!(
                (s.voltage - 1.).abs() < limit,
                "{method:?}: {} V",
                s.voltage
            );
        }
        // Alternation used to hold the step at its minimum for 99,001 steps.
        assert!(counts.accepted < 1000, "{method:?}: {counts:?}");
    }
}

/// A series resistance of 1 mOhm leaves a time constant of 1 ns, far below
/// the step. The charging current must still follow the slope.
#[test]
fn a_fast_time_constant_settles_after_a_corner() {
    let circuit =
        parse_netlist("V1 a 0 PWL(0 0 20u 0 60u 1 100u 1 140u .5)\nR1 a b 1m\nC1 b 0 1u\n")
            .unwrap();
    let points = [
        (0., 0.),
        (20e-6, 0.),
        (60e-6, 1.),
        (100e-6, 1.),
        (140e-6, 0.5),
    ];
    for method in METHODS {
        for max_step in [None, Some(2e-6)] {
            let (samples, _) = run(&circuit, "b", [1e-6, 200e-6], max_step, method);
            for corner in [20e-6, 60e-6, 100e-6, 140e-6] {
                let after: Vec<_> = samples.iter().filter(|s| s.time > corner).collect();
                for (n, s) in after.iter().take(8).enumerate() {
                    // The current settles with the time constant of 1 ns.
                    let old = slope(&points, corner);
                    let new = slope(&points, s.time);
                    let decay = (-(s.time - corner) / 1e-9).exp();
                    let exact = -1e-6 * (new + (old - new) * decay);
                    let error = (s.current - exact).abs();
                    // The current changes by 25 mA at the largest corner. The
                    // first sample may keep a few percent of that. Steps of
                    // a few time constants then follow the decay less closely.
                    let limit = match s.time - corner {
                        // One Euler step of a time constant leaves 1/2
                        // instead of 1/e, and the next a part of that.
                        delay
                            if (n < 2 || delay < 20e-9)
                                && method == IntegrationMethod::BackwardEuler =>
                        {
                            6e-3
                        }
                        _ if n == 0 => 2e-3,
                        delay if delay < 20e-9 => 5e-4,
                        _ => 1e-4,
                    };
                    assert!(
                        error < limit,
                        "{method:?} {max_step:?}: {error} A, step {n} after {corner} s"
                    );
                }
            }
        }
    }
}

/// Two points at the same time are a jump. Its impulse belongs to the first
/// step only. The ramp that follows must not inherit it.
#[test]
fn a_ramp_right_after_a_jump_starts_without_the_impulse() {
    let circuit = parse_netlist("V1 a 0 PWL(0 0 1u 0 1u 1 3u 2 3u 0 5u -1)\nC1 a 0 1n\n").unwrap();
    for method in METHODS {
        let (samples, _) = run(&circuit, "a", [50e-9, 5e-6], None, method);
        for (from, to, slope) in [(1e-6, 3e-6, 0.5e6), (3e-6, 5e-6, -0.5e6)] {
            // The sample at a jump keeps the value before it.
            let ramp = samples.iter().filter(|s| s.time > from && s.time <= to);
            let after: Vec<_> = ramp.skip(1).collect();
            assert!(after.len() > 10);
            for s in after {
                let error = (s.current + 1e-9 * slope).abs();
                assert!(error < 1e-8, "{method:?}: {error} A at {} s", s.time);
            }
        }
    }
}

/// Every knot of a sampled sine is a corner. An Euler step at each of them
/// would shift the phase by half a sample.
#[test]
fn a_densely_sampled_sine_keeps_second_order_accuracy() {
    const CYCLES: usize = 4;
    for (knots, limit) in [(40, 2e-3), (160, 1.5e-4)] {
        let points: String = (0..=knots * CYCLES)
            .map(|i| {
                let t = i as f64 / knots as f64;
                format!("{:e} {:e} ", t * 1e-3, 0.01 * (TAU * t).sin())
            })
            .collect();
        let circuit = parse_netlist(&format!(
            "V1 a 0 PWL({points})\nR1 a b 1k\nC1 b 0 159.154943n\n"
        ))
        .unwrap();
        let step = 1e-3 / knots as f64;
        let stop = CYCLES as f64 * 1e-3;
        for method in [IntegrationMethod::Trapezoidal, IntegrationMethod::Gear] {
            let (samples, _) = run(&circuit, "b", [step, stop], Some(step), method);
            // At the cutoff frequency the output is sin(wt - 45 deg) / sqrt 2.
            let worst = samples
                .iter()
                .filter(|s| s.time > 0.75 * stop)
                .map(|s| {
                    (100. * s.voltage - (TAU * (s.time * 1e3 - 0.125)).sin() * 0.5_f64.sqrt()).abs()
                })
                .fold(0., f64::max);
            println!("{method:?} {knots}: {worst}");
            assert!(worst < limit, "{method:?} with {knots} knots: {worst} V");
        }
    }
}

#[test]
fn a_failed_estimate_leaves_the_corner_with_an_euler_step() {
    let deck = "V1 a 0 PWL(0 0 1 1 2 1 3 0)\nC1 a 0 1\nR1 a 0 1k\n";
    let circuit = parse_netlist(deck).unwrap();
    let trapezoidal = IntegrationMethod::Trapezoidal;
    let (samples, plain) = run(&circuit, "a", [0.125, 3.], Some(0.125), trapezoidal);
    let first = samples.iter().find(|s| s.time > 1.).unwrap().time;
    // This source has no value in the middle of the first step after 1 s,
    // which only the private solve visits.
    let middle = 1. + 0.5 * (first - 1.);
    let circuit = parse_netlist(&format!(
        "{deck}B1 o 0 V={{V(a)*1e-15/({middle:e}-TIME)}}\nR3 o 0 1k\n"
    ))
    .unwrap();
    let (samples, counts) = run(&circuit, "a", [0.125, 3.], Some(0.125), trapezoidal);
    assert!(counts.corner_solves < plain.corner_solves, "{counts:?}");
    let flat = samples.iter().filter(|s| s.time > 1. && s.time <= 2.);
    for s in flat {
        let error = (s.current + s.voltage / 1e3).abs();
        assert!(error < 1e-9, "{error} A at {} s", s.time);
    }
}

/// The sample at a corner keeps the current of the left side, so a straight
/// line to the next sample loses half of that step.
#[test]
fn the_samples_of_one_edge_hold_its_charge() {
    for (deck, node, exact) in [
        (
            "V1 a 0 PULSE(0 5 1u 100n 100n 1u 9u)\nC1 a 0 1n\n",
            "a",
            -5e-9,
        ),
        ("V1 a 0 PWL(0 0 1u 0 2u 1)\nC1 a 0 1n\n", "a", -1e-9),
        // The flux of a coil, read as the voltage of its node.
        ("I1 0 b PWL(0 0 1u 0 1.1u 1)\nL1 b 0 1u\n", "b", 1e-6),
    ] {
        let circuit = parse_netlist(deck).unwrap();
        for (method, max_step) in METHODS
            .into_iter()
            .flat_map(|method| [None, Some(0.1e-6), Some(1e-9)].map(|max| (method, max)))
        {
            let (samples, _) = run(&circuit, node, [0.1e-6, 2e-6], max_step, method);
            let value = |s: &Sample| if node == "b" { s.voltage } else { s.current };
            let area: f64 = samples
                .windows(2)
                .map(|w| 0.5 * (value(&w[0]) + value(&w[1])) * (w[1].time - w[0].time))
                .sum();
            assert!(
                (area / exact - 1.).abs() < 2e-3,
                "{method:?} {max_step:?}: {area:e}, expected {exact:e}\n{deck}"
            );
        }
    }
}

/// Charge of the current of V1 by the trapezoidal rule.
fn charge(samples: &[Sample]) -> f64 {
    let parts = samples.windows(2);
    parts
        .map(|w| 0.5 * (w[0].current + w[1].current) * (w[1].time - w[0].time))
        .sum()
}

#[test]
fn an_edge_shorter_than_the_smallest_step_keeps_its_charge() {
    let deck = "V1 a 0 PULSE(0 5 1u 1n 1n 1u 1)\nC1 a 0 1n\n";
    let circuit = parse_netlist(deck).unwrap();
    for method in METHODS {
        // The smallest step is TSTEP/1000, so up to 100 times the edge.
        for step in [1e-6, 10e-6, 100e-6] {
            let (mut samples, _) = run(&circuit, "a", [step, 2. * step], None, method);
            samples.retain(|s| s.time < 1.9e-6);
            let ratio = charge(&samples) / -5e-9;
            assert!((ratio - 1.).abs() < 5e-3, "{method:?} {step}: {ratio}");
            // Without the plateau the loss after the first corner remains.
            samples.retain(|s| s.time < 1.0010001e-6);
            let ratio = charge(&samples) / -5e-9;
            assert!((ratio - 1.).abs() < 0.006, "{method:?} {step}: {ratio}");
        }
    }
}

/// The solver holds its steps at a thousandth of TSTEP here, so the edges and
/// the gaps between them are about one step long.
#[test]
fn close_edges_keep_their_charge_at_a_coarse_step() {
    let pulse = "V1 a 0 PULSE(0 5 1u 1n 1n 10n 1)\nC1 a 0 1n\n";
    // Another source has a corner right before and after each edge of V1.
    let pair = "V1 a 0 PWL(0 0 1u 0 1.01u 5 1.03u 5 1.04u 0 1.05u 0)\nC1 a 0 1n\n\
                V2 b 0 PWL(0 5 .98u 5 .99u 0 1.05u 0 1.06u 5)\nC2 b 0 1n\n";
    for (deck, plateau) in [(pulse, 1.011e-6), (pair, 1.03e-6)] {
        for step in [1e-6, 3e-6, 1e-5, 3e-5] {
            let circuit = parse_netlist(deck).unwrap();
            let (samples, _) = run(&circuit, "a", [step, 1e-4], None, METHODS[0]);
            let up = samples.partition_point(|sample| sample.time < plateau * (1. - 1e-9));
            let whole = charge(&samples);
            assert!(whole.abs() < 5e-9 * 0.006, "{whole} C at TSTEP {step}");
            let edge = charge(&samples[..=up]);
            assert!(
                (edge / -5e-9 - 1.).abs() < 0.006,
                "{edge} C at TSTEP {step}"
            );
        }
    }
}

/// A step far longer than the edge and the time constant must not replace the
/// charging current that the last sample shows.
#[test]
fn a_small_resistance_does_not_change_the_charge_of_an_edge() {
    for ohms in [0.1, 1., 5., 50.] {
        let deck = format!("V1 g 0 PULSE(0 10 100u 1n 1n 500u 1m)\nR1 g a {ohms}\nC1 a 0 1n\n");
        let circuit = parse_netlist(&deck).unwrap();
        for step in [1e-6, 3e-6, 1e-5] {
            let (samples, _) = run(&circuit, "a", [step, 3e-4], None, METHODS[0]);
            let ratio = charge(&samples) / -1e-8;
            assert!((ratio - 1.).abs() < 0.006, "{ohms} Ohm {step}: {ratio}");
        }
    }
}

/// The later ramp makes the pulse small compared with the range of V1.
#[test]
fn a_small_pulse_on_a_supply_keeps_its_charge() {
    // Corners far apart, and a few close ones, are no sampled waveform.
    let spaced: String = (20..30).map(|i| format!("{i}u 10 ")).collect();
    for (tail, resistor) in [
        ("50.2u 10.1 50.3u 10 100u 10", "R1 a b 10m"),
        ("100u 10.1", "R1 a b 1u"),
    ] {
        let circuit = parse_netlist(&format!(
            "V1 a 0 PWL(0 0 10u 10 {spaced} 49.7u 10 49.8u 10 49.9u 10 50u 10 50.1u 10.1 {tail})\n\
             {resistor}\nC1 b 0 1u\n"
        ))
        .unwrap();
        let (mut samples, _) = run(&circuit, "b", [1e-7, 1e-4], None, METHODS[0]);
        if tail.starts_with("100u") {
            // The current ends with the edge.
            for s in samples.iter().filter(|s| s.time > 50.11e-6) {
                assert!(s.current.abs() < 1e-2, "{} A at {} s", s.current, s.time);
            }
        }
        samples.retain(|s| s.time > 40e-6 && s.time < 50.2e-6 * (1. + 1e-9));
        let ratio = charge(&samples) / -1e-7;
        assert!((ratio - 1.).abs() < 0.01, "{tail}: {ratio}");
    }
}

/// The step after the last sample is long. It must not repeat the charge that
/// the last sample shows.
#[test]
fn a_sampled_waveform_that_stops_keeps_its_charge() {
    let points: String = (0..20)
        .map(|i| format!("{}u {} ", 20. + 0.1 * i as f64, 10. + 0.001 * i as f64))
        .collect();
    let deck = format!("V1 a 0 PWL(0 0 10u 10 {points})\nC1 a 0 1u\n");
    let circuit = parse_netlist(&deck).unwrap();
    for step in [1e-7, 1e-4] {
        let (mut samples, _) = run(&circuit, "a", [step, 1e-4], None, METHODS[0]);
        samples.retain(|s| s.time > 15e-6);
        let ratio = charge(&samples) / -19e-9;
        assert!((ratio - 1.).abs() < 0.01, "{step}: {ratio}");
    }
}

/// A steep edge after many close corners is no smooth waveform, even if one
/// step could span them all.
#[test]
fn an_edge_after_many_close_corners_keeps_its_charge() {
    let flat = |range: std::ops::Range<usize>, value: f64| -> String {
        range
            .map(|i| format!("{}n {value} ", 100 + 10 * i))
            .collect()
    };
    let (before, after) = (flat(0..10, 0.), flat(10..20, 5.));
    for points in [
        // The edge is the last segment, or more corners follow it.
        format!("{before} 200n 5"),
        format!("{before} {after}"),
        "28.376469u 0 28.385382u 0 28.397056u 0 28.538567u 2.4 28.573709u 4.26 28.613804u 2.69 \
         28.614163u 2.69 28.662449u -4.85 28.662709u 5"
            .into(),
    ] {
        let circuit = parse_netlist(&format!("V1 a 0 PWL(0 0 {points})\nC1 a 0 1n\n")).unwrap();
        for step in [1e-8, 1e-6, 3e-5, 1e-4] {
            let (samples, _) = run(&circuit, "a", [step, 1e-4], None, METHODS[0]);
            let ratio = charge(&samples) / -5e-9;
            assert!((ratio - 1.).abs() < 0.02, "{points} {step}: {ratio}");
        }
    }
}

/// Small noise on a large supply has a corner at every step. The current must
/// follow each slope there, and errors must not add up.
#[test]
fn small_noise_on_a_supply_does_not_leave_a_ringing_current() {
    const STEP: f64 = 1e-7;
    let noise = |i: usize| 10. + 1e-4 * ((i * i % 7) as f64);
    let mut points = "0 0 1u 10 ".to_string();
    for i in 0..400 {
        points += &format!("{:e} {} ", 2e-6 + i as f64 * STEP, noise(i));
    }
    let circuit = parse_netlist(&format!("V1 a 0 PWL({points})\nC1 a 0 1u\n")).unwrap();
    for method in METHODS {
        let (samples, counts) = run(&circuit, "a", [STEP, 41e-6], None, method);
        for i in 20..389 {
            let time = 2e-6 + i as f64 * STEP;
            let expected = -1e-6 * (noise(i) - noise(i - 1)) / STEP;
            let sample = samples
                .iter()
                .find(|s| s.time > time - 0.01 * STEP)
                .unwrap();
            assert!(
                (sample.current - expected).abs() < 1e-5,
                "{method:?} {i}: {} vs {expected} A",
                sample.current
            );
        }
        // The first ramp and the plateau after it take about 9400 steps, each
        // corner about nine more.
        assert!(counts.accepted < 13200, "{method:?}: {counts:?}");
    }
}

#[test]
fn an_edge_and_a_gap_of_one_time_spacing_still_advance() {
    let circuit = parse_netlist(
        "V1 a 0 PWL(0 0 1 0 1.0000000000000002 5 1.0000000000000004 5 2 0)\nC1 a 0 1n\n",
    )
    .unwrap();
    let (samples, _) = run(&circuit, "a", [0.1, 2.], None, METHODS[0]);
    assert!(samples.windows(2).all(|pair| pair[0].time < pair[1].time));
    assert_eq!(samples.last().unwrap().time, 2.);
}

#[test]
fn a_jump_spreads_its_impulse_over_a_whole_step() {
    let circuit = parse_netlist("V1 a 0 PWL(0 0 1u 0 1u 5 3u 5)\nC1 a 0 1n\n").unwrap();
    for method in METHODS {
        let (samples, _) = run(&circuit, "a", [0.1e-6, 3e-6], None, method);
        let ratio = charge(&samples) / -5e-9;
        assert!((0.49..1.001).contains(&ratio), "{method:?}: {ratio}");
    }
}

/// The step after a corner must not exceed the limits that are in force.
#[test]
fn a_corner_does_not_lengthen_the_steps_of_a_switch_or_a_sine() {
    // The gate stops rising just after it closes the switch. The capacitor
    // then charges through 1010 ohm beside 5 kohm.
    let thresholds = [0., 0.01, 0.03, 0.07, 0.12, 2.5, 4.9];
    let steps = [1e-6, 3e-6, 10e-6, 100e-6];
    for (step, threshold) in steps.iter().flat_map(|s| thresholds.map(|t| (*s, t))) {
        let circuit = parse_netlist(&format!(
            "V1 g 0 PULSE(0 5 5u 1n 1n 2u 200u)\nV2 v 0 5\nR1 v d 1k\nS1 d b g 0 SX\n\
             C1 b 0 1p\nR2 b 0 5k\n.model SX SW(VT={threshold} RON=10 ROFF=1g)\n"
        ))
        .unwrap();
        let (samples, _) = run(&circuit, "b", [step, 7e-6], None, METHODS[0]);
        for s in &samples {
            let time = (s.time - 5e-6 - 0.2e-9 * threshold).max(0.);
            let exact =
                5. * 5000. / 6010. * (1. - (-time * (1. / 1010. + 1. / 5000.) / 1e-12).exp());
            let error = (s.voltage - exact).abs();
            assert!(error < 1e-3, "{error} V at {} s", s.time);
        }
    }
    // The source starts at 100 us. V = I (1 - cos wt) / wC reaches 0.6366 V.
    let circuit = parse_netlist("I1 0 a SIN(0 1m 500k 100u)\nC1 a 0 1n\nR1 a 0 100meg\n").unwrap();
    let (samples, _) = run(&circuit, "a", [1e-3, 1e-3], None, METHODS[0]);
    let highest = samples.iter().map(|s| s.voltage).fold(0., f64::max);
    assert!((0.62..0.65).contains(&highest), "{highest} V");
}

#[test]
fn a_split_step_does_not_override_the_error_control() {
    // The transistor turns on during the second ramp.
    let circuit = parse_netlist(
        "V1 a 0 PWL(0 0 1m 0 3m 10)\nV2 v 0 5\nR1 a c 10k\nQ1 b c 0 QX\nR2 v b 1k\nC1 b 0 100n\n\
         .model QX NPN(BF=100 CJE=5p CJC=3p TF=.3n)\n",
    )
    .unwrap();
    let window = [200e-6, 3e-3];
    let (samples, _) = run(&circuit, "b", window, None, METHODS[0]);
    let (fine, _) = run(&circuit, "b", window, Some(0.5e-6), METHODS[0]);
    let mut worst = 0_f64;
    for s in samples.iter().filter(|s| s.time > 0.) {
        let at = fine
            .partition_point(|f| f.time < s.time)
            .min(fine.len() - 1);
        let (a, b) = (&fine[at - 1], &fine[at]);
        let part = (s.time - a.time) / (b.time - a.time);
        let error = (s.voltage - a.voltage - part * (b.voltage - a.voltage)).abs();
        worst = error.max(worst);
    }
    println!("{worst}");
    assert!(worst < 1e-3, "{worst} V");
}

#[test]
fn a_fixed_grid_gets_no_step_of_another_length() {
    let circuit = parse_netlist("V1 a 0 PWL(0 0 1 0 3 1)\nC1 a 0 1\n").unwrap();
    let mut analysis = TransientAnalysis::new(4., 0.125);
    analysis.timestep_controller.min_timestep = 0.125;
    analysis.timestep_controller.max_timestep = 0.125;
    let trace = analysis.run(&circuit).unwrap();
    assert_eq!(trace.time_points.len(), 33);
    analysis.timestep_controller.grow_factor = 1.;
    analysis.timestep_controller.min_timestep = 1e-6;
    let trace = analysis.run(&circuit).unwrap();
    let steps: Vec<_> = trace.time_points.windows(2).map(|w| w[1] - w[0]).collect();
    // The step at the start of the ramp comes from its limit per step.
    let at = trace.time_points.iter().position(|t| *t == 1.).unwrap();
    assert!(
        (steps[at] - 0.004_f64.sqrt()).abs() < 1e-12,
        "{:?}",
        &steps[at..at + 5]
    );
}

#[test]
fn each_corner_counts_its_private_solves() {
    for (points, solves) in [
        // Two solves on each of three short steps.
        ("0 0 1u 0 2u 1", 6),
        // The step after a jump is a whole Euler step without an estimate.
        ("0 0 1u 0 1u 1 2u 1", 4),
        ("0 0 2u 1", 0),
    ] {
        let circuit = parse_netlist(&format!("V1 a 0 PWL({points})\nC1 a 0 1n\n")).unwrap();
        let (_, counts) = run(&circuit, "a", [0.1e-6, 2e-6], None, METHODS[0]);
        assert_eq!(counts.corner_solves, solves, "{points}");
    }
}

/// One short step per corner must not hold back those that follow.
#[test]
fn many_corners_cost_few_more_steps() {
    const KNOTS: usize = 100;
    let points: String = (0..KNOTS)
        .map(|i| format!("{i}u {} ", (i * i % 7) as f64 / 70.))
        .collect();
    let circuit = parse_netlist(&format!("V1 a 0 PWL({points})\nR1 a b 1k\nC1 b 0 1n\n")).unwrap();
    let (_, counts) = run(
        &circuit,
        "b",
        [1e-6, KNOTS as f64 * 1e-6],
        None,
        IntegrationMethod::Trapezoidal,
    );
    // The ramps alone take about 145 steps each.
    assert!(counts.accepted < 165 * KNOTS, "{counts:?}");
}

#[test]
fn only_circuits_with_storage_need_estimates() {
    let circuit = parse_netlist("V1 a 0 PWL(0 0 1u 1 3u 0)\nR1 a 0 1k\n").unwrap();
    let (_, counts) = run(&circuit, "a", [0.1e-6, 4e-6], None, METHODS[0]);
    assert_eq!(counts.corner_solves, 0, "{counts:?}");
}

/// The junction charge q = CJO VJ (1 - (1 - V/VJ)^(1-M)) / (1-M) gives the
/// current C(V) dV/dt in reverse bias.
#[test]
fn a_junction_capacitance_follows_the_slope_on_both_sides_of_a_corner() {
    let circuit = parse_netlist(
        "V1 a 0 PWL(0 -1 1u -1 2u -5 4u -5 5u -2)\nD1 a 0 DX\n.model DX D(IS=1e-18 CJO=1n VJ=1 M=.5)\n",
    )
    .unwrap();
    let points = [
        (0., -1.),
        (1e-6, -1.),
        (2e-6, -5.),
        (4e-6, -5.),
        (5e-6, -2.),
    ];
    for method in METHODS {
        let (samples, _) = run(&circuit, "a", [10e-9, 6e-6], Some(10e-9), method);
        for s in &samples[1..] {
            let middle = s.voltage - 0.5 * 10e-9 * slope(&points, s.time);
            let exact = -1e-9 / (1. - middle).sqrt() * slope(&points, s.time);
            let error = (s.current - exact).abs();
            assert!(error < 4e-5, "{method:?}: {error} A at {} s", s.time);
        }
    }
}

/// Runs with more corners take fewer steps after each. The current must still
/// follow the slope, and a run with very many corners must not slow down.
#[test]
fn long_pulse_trains_and_sampled_sources_stay_within_the_step_limit() {
    // 1600 corners. The charging current is 50 mA for 200 ns in each 10 us.
    let deck = "V1 a 0 PULSE(0 5 1u 100n 100n 4u 10u)\nC1 a 0 1n\n";
    let circuit = parse_netlist(deck).unwrap();
    for method in METHODS {
        let (samples, counts) = run(&circuit, "a", [1e-6, 4e-3], None, method);
        let square: f64 = samples
            .windows(2)
            .map(|w| {
                let [a, b] = [w[0].current, w[1].current];
                (a * a + a * b + b * b) / 3. * (w[1].time - w[0].time)
            })
            .sum();
        let rms = (square / 4e-3).sqrt();
        let exact = 0.05 * (0.2_f64 / 10.).sqrt();
        assert!((rms / exact - 1.).abs() < 0.02, "{method:?}: {rms}");
        assert_eq!(
            counts.corner_solves,
            if method == METHODS[0] || method == METHODS[1] {
                3200
            } else {
                0
            },
            "{method:?}"
        );
    }

    // A flat or straight part has points but no corners.
    let table = |count: usize, value: &dyn Fn(usize) -> f64| -> String {
        (0..count).map(|i| format!("{i}u {} ", value(i))).collect()
    };
    let deck =
        |points: String| parse_netlist(&format!("V1 a 0 PWL({points})\nC1 a 0 1n\n")).unwrap();
    let straight = deck(table(300, &|i| i as f64 * 1e-6));
    let (_, counts) = run(&straight, "a", [1e-6, 299e-6], None, METHODS[0]);
    assert_eq!((counts.accepted, counts.corner_solves), (299, 0));

    // The sine is straight where it passes zero, so not each point is a corner.
    for (count, solves, steps) in [(24_000, 47_248, 48_000), (26_000, 0, 26_000)] {
        let sampled = deck(table(count, &|i| 0.01 * (i as f64 * TAU / 128.).sin()));
        let stop = (count - 1) as f64 * 1e-6;
        let (_, counts) = run(&sampled, "a", [1e-6, stop], None, METHODS[0]);
        assert!(counts.accepted <= steps, "{counts:?}");
        assert!(counts.corner_solves.abs_diff(solves) < 10, "{counts:?}");
    }
}

#[test]
fn a_delayed_sine_does_not_leave_a_ringing_current() {
    let circuit = parse_netlist("V1 a 0 SIN(0 1 1k 10u)\nC1 a 0 1u\n").unwrap();
    let (samples, _) = run(&circuit, "a", [1e-6, 200e-6], None, METHODS[0]);
    for sample in samples.iter().filter(|sample| sample.time > 12e-6) {
        let exact = -1e-6 * TAU * 1e3 * (TAU * 1e3 * (sample.time - 10e-6)).cos();
        let error = sample.current - exact;
        assert!(error.abs() < 2e-5, "{}: {error}", sample.time);
    }
}

#[test]
fn points_after_the_stop_time_are_no_corners() {
    // Too many corners switch the estimates off.
    let late: String = (0..26_000)
        .map(|i| format!("{}u {} ", 100 + i, i % 2))
        .collect();
    let deck = format!("V1 a 0 PWL(0 0 10u 0 10.01u 1 {late})\nC1 a 0 1u\n");
    let circuit = parse_netlist(&deck).unwrap();
    let (samples, _) = run(&circuit, "a", [1e-6, 50e-6], None, METHODS[0]);
    for sample in samples.iter().filter(|sample| sample.time > 11e-6) {
        let error = sample.current * 89.99 - 1.0;
        assert!(error.abs() < 1e-3, "{}: {}", sample.time, sample.current);
    }
}

#[test]
fn a_switch_right_before_a_corner_keeps_its_short_steps() {
    // The step from before the switch must not return at the corner of VF.
    let circuit = parse_netlist(
        "V2 v 0 5\nR1 v b 101\n\
         VC c 0 PWL(0 0 1u 0 1.5u .1 1.486307037e-05 .1 1.486407037e-05 5)\n\
         S1 b o c 0 SX\nC1 o 0 1p\nR3 o 0 100meg\n\
         VF f 0 PWL(0 1 1.48635745495e-05 1 4.45907236485e-05 1)\nRF f 0 1k\n\
         .model SX SW(VT=2.5 RON=1 ROFF=100g)\n",
    )
    .unwrap();
    let (samples, _) = run(&circuit, "o", [6.058e-6, 2.97271e-5], None, METHODS[0]);
    let closed = 1.486307037e-5 + 1e-9 * (2.5 - 0.1) / (5.0 - 0.1);
    let tau = 102.0 * 1e-12;
    for part in [0.5, 1.0, 2.0, 3.0, 5.0, 10.0] {
        let time = closed + part * tau;
        let next = samples.iter().position(|sample| sample.time >= time);
        let [a, b] = [&samples[next.unwrap() - 1], &samples[next.unwrap()]];
        let share = (time - a.time) / (b.time - a.time);
        let voltage = a.voltage + (b.voltage - a.voltage) * share;
        let exact = 5.0 * (1.0 - f64::exp(-part));
        assert!((voltage - exact).abs() < 0.25, "{part}: {voltage} {exact}");
    }
}

/// Evenly sampled flat points before an edge do not make it a smooth waveform.
#[test]
fn an_edge_after_a_sampled_plateau_keeps_its_charge_at_any_step() {
    let flat: String = (10..=30).map(|i| format!("{i}u 10 ")).collect();
    let deck = |tail: &str| format!("V1 a 0 PWL(0 0 {flat} 31u 10.1 {tail})\nC1 b 0 1u\n");
    for (deck, window) in [
        (deck("60u 10.1") + "R1 a b 100m\n", [29.5e-6, 35e-6]),
        (deck("32u 10.1 33u 10.1") + "R1 a b 1u\n", [29.5e-6, 31e-6]),
        (deck("74u 10.1 75u 15.2") + "R1 a b 1u\n", [29.5e-6, 40e-6]),
    ] {
        let circuit = parse_netlist(&deck).unwrap();
        for step in [1e-7, 1e-6, 2e-6, 5e-6, 3e-5] {
            let (mut samples, _) = run(&circuit, "a", [step, 6e-5], None, METHODS[0]);
            samples.retain(|s| s.time > window[0] && s.time < window[1] * (1. + 1e-9));
            let ratio = charge(&samples) / -1e-7;
            assert!((ratio - 1.).abs() < 0.01, "{step} {deck}: {ratio}");
        }
    }
}

/// A window can end on the plateau after an edge. The current must not
/// alternate there, with any step and time constant.
#[test]
fn the_current_settles_on_the_plateau_after_an_edge() {
    for (edge, ohms, farads) in [
        (100e-9, 1e-3, 1e-6),
        (10e-9, 0.1, 1e-9),
        (10e-9, 1., 1e-9),
        (10e-9, 100., 1e-9),
        (1e-9, 0.1, 1e-9),
        (1e-6, 5., 1e-9),
    ] {
        let circuit = parse_netlist(&format!(
            "V1 a 0 PWL(0 0 3u 0 {:e} 1)\nR1 a b {ohms}\nC1 b 0 {farads}\n",
            3e-6 + edge
        ))
        .unwrap();
        let tau = ohms * farads;
        for step in [edge, 1e-7, 1e-6, 1e-5] {
            let (samples, _) = run(&circuit, "a", [step, 120e-6], None, METHODS[0]);
            // Peak current of the edge.
            let peak = farads / edge * (1. - (-edge / tau).exp());
            let settled = samples.iter().filter(|s| s.time > 3e-6 + edge + 12. * tau);
            for s in settled {
                assert!(
                    s.current.abs() < 5e-3 * peak,
                    "{edge} {ohms} {farads} {step}: {} of {peak} A at {}",
                    s.current,
                    s.time
                );
            }
            let ratio = charge(&samples) / -farads;
            assert!((ratio - 1.).abs() < 0.01, "{edge} {ohms} {step}: {ratio}");
        }
    }
}

/// With many corners the usual step returns right after each short one. It must
/// not replace the shorter steps that another part of the circuit needs.
#[test]
fn many_corners_do_not_lengthen_the_steps_of_another_circuit() {
    let points: String = (0..2000)
        .map(|i| format!("{i}e-7 {:e} ", 1e-9 * (f64::from(i) * TAU / 128.).sin()))
        .collect();
    let deck = format!("Vm m 0 PWL({points})\nCm m 0 1p\nI1 0 a PWL(0 0 200u 50u)\nC1 a 0 1n\n");
    let circuit = parse_netlist(&deck).unwrap();
    let (samples, _) = run(&circuit, "a", [1e-7, 2e-4], None, METHODS[0]);
    let longest = samples
        .windows(2)
        .filter(|w| w[0].time > 90e-6 && w[1].time < 110e-6);
    let longest = longest.map(|w| w[1].time - w[0].time).fold(0., f64::max);
    assert!(longest < 6e-8, "{longest}");
}

#[test]
fn an_ideal_jump_needs_no_further_short_steps() {
    let deck = "V1 a 0 PULSE(0 1 10u 0 0 1 2)\nR1 a b 1k\nC1 b 0 1n\n";
    let circuit = parse_netlist(deck).unwrap();
    let (samples, counts) = run(&circuit, "b", [1e-6, 40e-6], None, METHODS[0]);
    let edge = samples.partition_point(|s| s.time <= 10e-6);
    let first = samples[edge].time - samples[edge - 1].time;
    assert!((0.9e-9..1.6e-9).contains(&first), "{first} {counts:?}");
}

/// The steps on a ramp can be shorter than the smallest usual one. After its
/// end they must not return to it at once, or a fast switch overshoots.
#[test]
fn steps_grow_past_the_end_of_a_ramp_much_shorter_than_tstep() {
    let circuit = parse_netlist(
        "V1 a 0 PWL(0 0 3.63085m 0 3.63139m 5)\nV2 v 0 5\nR1 a c 10k\nQ1 b c 0 QX\nR2 v b 1k\n\
         C1 b 0 15.04n\n.MODEL QX NPN(BF=100 CJE=5p CJC=3p TF=.3n)\n",
    )
    .unwrap();
    let (samples, _) = run(&circuit, "b", [5.3e-3, 5.3e-3], None, METHODS[0]);
    let low = samples.iter().map(|s| s.voltage).fold(5., f64::min);
    // The transistor saturates at 0.07 V. One step of 5.3 us gave -3.3 V.
    assert!((-0.7..0.071).contains(&low), "{low}");
}
