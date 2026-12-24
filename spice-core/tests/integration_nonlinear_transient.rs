//! Nonlinear behavioral sources in transient analysis against closed forms.
use spice_core::{
    analysis::{TransientAnalysis, TransientResult, TransientStartup, TransientStepCounts},
    circuit::Circuit,
    parser::parse_netlist,
    SpicError,
};
use std::ops::ControlFlow;

fn run(
    deck: &str,
    (stop, step): (f64, f64),
    startup: TransientStartup,
) -> Result<(Circuit, TransientResult, TransientStepCounts), SpicError> {
    run_analysis(deck, &TransientAnalysis::new(stop, step), startup)
}

fn run_analysis(
    deck: &str,
    analysis: &TransientAnalysis,
    startup: TransientStartup,
) -> Result<(Circuit, TransientResult, TransientStepCounts), SpicError> {
    let circuit = parse_netlist(deck)?;
    let mut counts = TransientStepCounts::default();
    let mut result = TransientResult {
        time_points: Vec::new(),
        voltages: Vec::new(),
    };
    let flow =
        analysis.visit_window_with_counts(&circuit, 0.0, None, startup, &mut counts, |sample| {
            result.time_points.push(sample.time);
            result
                .voltages
                .push(nalgebra::DVector::from_column_slice(sample.voltages));
            Ok(ControlFlow::Continue(()))
        })?;
    assert!(flow.is_continue());
    Ok((circuit, result, counts))
}

fn trace(circuit: &Circuit, result: &TransientResult, node: &str) -> Vec<(f64, f64)> {
    result.node_voltage(circuit.get_node_index(node).unwrap())
}

fn close(actual: f64, expected: f64, error: f64) {
    assert!(
        (actual - expected).abs() <= error,
        "{actual:e} vs {expected:e}"
    );
}

const FROM_BIAS: TransientStartup = TransientStartup::OperatingPoint;
const FROM_IC: TransientStartup = TransientStartup::UseInitialConditions;

#[test]
fn every_sample_satisfies_the_expression() {
    let deck = "V1 a 0 SIN(0.5 2 5k)\nR1 a s 1k\nVs s 0 0\n\
        B1 p 0 V={V(a)*V(a)-3*V(a)}\nR2 p 0 1k\n\
        B2 0 q I={1m*exp(-abs(V(a)))*(1+1k*TIME)}\nR3 q 0 1k\n\
        B3 r 0 V={time > 0 ? sin(1k*time)/(1k*time) : 1}\nR4 r 0 1k\n\
        B4 t 0 V={tanh(1k*I(Vs))^2}\nR5 t 0 1k\n";
    let (circuit, result, _) = run(deck, (4e-4, 1e-5), FROM_BIAS).unwrap();
    let column = |node| trace(&circuit, &result, node);
    let (a, p, q, r, t) = (
        column("a"),
        column("p"),
        column("q"),
        column("r"),
        column("t"),
    );
    assert!(a.len() > 100);
    for i in 0..a.len() {
        let (time, x) = a[i];
        close(p[i].1, x * x - 3.0 * x, 1e-8);
        close(q[i].1, (-x.abs()).exp() * (1.0 + 1e3 * time), 1e-8);
        let phase = 1e3 * time;
        let sinc = if time > 0.0 { phase.sin() / phase } else { 1.0 };
        close(r[i].1, sinc, 1e-8);
        close(t[i].1, x.tanh().powi(2), 1e-8);
    }
}

#[test]
fn a_capacitor_with_a_quadratic_load_discharges_hyperbolically() {
    // C dv/dt = -K v² from 1 V gives v = 1 / (1 + K t / C).
    let deck = "C1 a 0 1u IC=1\nB1 a 0 I={1m*V(a)*V(a)}\n";
    let (circuit, result, _) = run(deck, (5e-3, 1e-5), FROM_IC).unwrap();
    for (time, voltage) in trace(&circuit, &result, "a") {
        close(voltage, 1.0 / (1.0 + 1e3 * time), 1e-4);
    }
}

#[test]
fn a_jump_in_time_has_a_sample_on_each_side() {
    const EDGE: f64 = 1.2345e-6;
    let deck = "B1 a 0 V={time > 1.2345u ? 5 : 0}\nR1 a c 1k\nC1 c 0 1n\n";
    let (circuit, result, counts) = run(deck, (6e-6, 1e-7), FROM_BIAS).unwrap();
    let a = trace(&circuit, &result, "a");
    let after = a.iter().position(|&(_, v)| v > 2.5).unwrap();
    // The bracket is far shorter than the time constant of 1 µs.
    assert!(a[after - 1].0 <= EDGE && a[after].0 > EDGE);
    assert!(a[after].0 - a[after - 1].0 < 1e-9);
    assert!(counts.rejected() < 60);
    for (time, voltage) in trace(&circuit, &result, "c") {
        let expected = -5.0 * (-(time - EDGE).max(0.0) / 1e-6).exp_m1();
        close(voltage, expected, 2e-3);
    }
}

#[test]
fn a_comparator_switches_where_its_input_crosses() {
    // The ramp of 1 V/µs passes 0.3337 V, and 5 V then charge 1 nF.
    const EDGE: f64 = 0.3337e-6;
    let deck = "V1 r 0 PWL(0 0 1u 1)\nV2 k 0 0.3337\nB1 a 0 V=V(r)>V(k) ? 5 : 0\n\
        R1 a c 1k\nC1 c 0 1n\n";
    let (circuit, result, _) = run(deck, (1e-6, 5e-8), FROM_BIAS).unwrap();
    for (time, voltage) in trace(&circuit, &result, "c") {
        let expected = -5.0 * (-(time - EDGE).max(0.0) / 1e-6).exp_m1();
        close(voltage, expected, 2e-3);
    }
}

#[test]
fn a_relaxation_oscillator_keeps_its_period() {
    // The output holds the threshold at 3 V or 2 V, and 5 V or 0 V drive the
    // capacitor. Either way takes RC ln(3/2).
    let deck = "B1 o 0 V={V(c) > (V(o)>2.5 ? 3 : 2) ? 0 : 5}\nR1 o c 1k\nC1 c 0 1n\n";
    let (circuit, result, _) = run(deck, (5e-6, 1e-8), FROM_IC).unwrap();
    let out = trace(&circuit, &result, "o");
    let edges: Vec<f64> = out
        .windows(2)
        .filter(|w| (w[0].1 > 2.5) != (w[1].1 > 2.5))
        .map(|w| f64::midpoint(w[0].0, w[1].0))
        .collect();
    let half = 1e-6 * 1.5f64.ln();
    assert_eq!(edges.len(), 11);
    // The first charge starts at zero.
    close(edges[0], 1e-6 * 2.5f64.ln(), 1e-9);
    for pair in edges.windows(2) {
        close(pair[1] - pair[0], half, 1e-9);
    }
}

#[test]
fn a_comparator_with_hysteresis_follows_a_slow_ramp_with_a_short_minimum_step() {
    // The output holds the other state until 100*(V(a) - 0.4*5) = -5. It then
    // leaves with RC/39 = 2.6 ns, less than the default minimum step of 10 ns.
    let deck = "V1 a 0 PWL(0 -3 1m 3 2m -3)\nB1 x 0 V=limit(100*(V(a)+0.4*V(o)),-5,5)\n\
        R1 x o 1k\nC1 o 0 100p\n";
    let mut analysis = TransientAnalysis::new(2e-3, 1e-5);
    analysis.timestep_controller.min_timestep = 1e-14;
    let (circuit, result, _) = run_analysis(deck, &analysis, FROM_BIAS).unwrap();
    let (a, o) = (trace(&circuit, &result, "a"), trace(&circuit, &result, "o"));
    let flips: Vec<f64> = (1..o.len())
        .filter(|&i| (o[i - 1].1 > 0.0) != (o[i].1 > 0.0))
        .map(|i| a[i].1)
        .collect();
    assert_eq!(flips.len(), 2, "{flips:?}");
    // The ramp of 6 V/ms moves on by less than 1 mV during the change.
    close(flips[0], 1.95, 1e-3);
    close(flips[1], -1.95, 1e-3);
}

#[test]
fn a_step_across_a_corner_ends_at_a_solution_or_with_an_error() {
    // V(d) falls with V(a) until the source turns around at 0 V. The only
    // solution below is -4.99996 V. A stop there is no fault.
    for capacitor in ["1p", "10p", "100p"] {
        let deck = format!(
            "V1 a 0 PWL(0 1 1u -1)\nR1 a d 1k\nB1 d 0 I=100*abs(V(d))*(1+V(d)/5)\n\
             C1 d 0 {capacitor}\n"
        );
        let mut analysis = TransientAnalysis::new(2e-6, 1e-8);
        let last = |analysis: &TransientAnalysis| {
            let (circuit, result, _) = run_analysis(&deck, analysis, FROM_BIAS)?;
            Ok::<_, SpicError>(trace(&circuit, &result, "d").pop().unwrap().1)
        };
        if let Ok(end) = last(&analysis) {
            close(end, -4.99996, 1e-6);
        }
        // The jump takes shorter steps than the default minimum of 10 ps.
        analysis.timestep_controller.min_timestep = 1e-15;
        close(last(&analysis).unwrap(), -4.99996, 1e-6);
    }
}

#[test]
fn a_corner_needs_no_extra_samples() {
    let deck = |expression: &str| {
        format!("V1 a 0 SIN(0 1 1k)\nB1 o 0 V={{{expression}}}\nR1 o c 1k\nC1 c 0 10n\n")
    };
    let count = |expression: &str| {
        let (_, _, counts) = run(&deck(expression), (7e-4, 1e-5), FROM_BIAS).unwrap();
        (counts.accepted, counts.rejected())
    };
    let smooth = count("max(V(a),0)");
    assert_eq!(count("V(a)>0 ? V(a) : 0"), smooth);
    assert_eq!(smooth.1, 0);
}

#[test]
fn losing_the_domain_during_a_run_names_the_source_and_time() {
    let deck = "V1 a 0 PWL(0 1 1m -1)\nB1 o 0 V={ln(V(a))}\nR1 o 0 1k\n";
    let error = run(deck, (1e-3, 1e-5), FROM_BIAS).err().unwrap();
    let text = error.to_string();
    for part in ["'B1'", "'LN' has no value", "t=5."] {
        assert!(text.contains(part), "{text}");
    }
}

#[test]
fn a_gain_that_vanishes_at_time_zero_is_still_nonlinear() {
    let deck = "V1 a 0 PWL(0 1 1 3)\nB1 o 0 V={TIME*V(a)^2}\nR1 o 0 1k\n";
    let (circuit, result, _) = run(deck, (1.0, 0.1), FROM_BIAS).unwrap();
    for (time, voltage) in trace(&circuit, &result, "o") {
        close(voltage, time * (1.0 + 2.0 * time).powi(2), 1e-8);
    }
}
