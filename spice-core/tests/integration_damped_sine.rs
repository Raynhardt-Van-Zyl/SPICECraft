use spice_core::{
    analysis::TransientAnalysis,
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    parser::parse_netlist,
};
use std::f64::consts::TAU;

fn trace(deck: &str) -> Vec<(f64, f64)> {
    let mut session = SimulationSession::from_netlist(deck).unwrap();
    let out = session.circuit().get_node_index("out").unwrap();
    let RunOutput::Transient { result, .. } = session.run(AnalysisRequest::Infer).unwrap() else {
        panic!("expected transient");
    };
    result.node_voltage(out)
}

#[test]
fn startup_current_resolves_the_envelope_before_integrating_charge() {
    // At 1 kHz the period is a thousand times the envelope time constant.
    // 1 mA * 1 µs / 1 nF = 1 V. The phase turns the sine into a cosine.
    let z = TAU * 1e-3;
    for sign in [-1., 1.] {
        let deck = format!("I1 0 out SIN(0 {sign}m 1k 0 1Meg 90)\nC1 out 0 1n\n.tran 10u 10u UIC");
        let samples = trace(&deck);
        assert_eq!(samples.last().unwrap().0, 10e-6);
        for &(time, actual) in &samples[1..] {
            let u = time * 1e6;
            let (s, c) = (z * u).sin_cos();
            let expected = sign * (1. + (-u).exp() * (z * s - c)) / (1. + z * z);
            assert!(
                (actual - expected).abs() < 1.01e-3 * expected.abs(),
                "at {time}: {actual} vs {expected}"
            );
        }
    }
}

#[test]
fn a_clipped_rising_lobe_integrates_even_below_the_controller_floor() {
    // The 30 ns visible portion ends before one nominal envelope interval.
    // The source starts at zero, so integrate the sine instead of the cosine.
    let samples = trace("I1 0 out SIN(0 1m 1k 0 1Meg)\nC1 out 0 1n\n.tran 100u 30n UIC");
    let z = TAU * 1e-3;
    let u = 0.03_f64;
    let (s, c) = (z * u).sin_cos();
    let expected = (z - (-u).exp() * (s + z * c)) / (1. + z * z);
    let actual = samples.last().unwrap().1;
    assert!((actual - expected).abs() < 1e-3 * expected, "{actual}");
}

#[test]
fn delayed_rc_response_resolves_decay_even_at_zero_frequency() {
    for (frequency, phase, sign) in [(1000., 90., 1.), (0., -90., -1.)] {
        let deck = format!(
            "V1 in 0 SIN(0 1 {frequency} 10u 1Meg {phase})\nR1 in out 1k\nC1 out 0 1n\n.tran 10u 20u"
        );
        let samples = trace(&deck);
        assert_eq!(
            samples[1].0, 10e-6,
            "the delay should remain a single flat interval"
        );
        assert_eq!(samples.last().unwrap().0, 20e-6);
        let z = TAU * frequency * 1e-6;
        for (time, actual) in samples {
            // The source and RC time constants both equal 1 µs. Integrating
            // d(exp(u) * Vout)/du = cos(z*u) includes the held initial bias.
            let u = ((time - 10e-6) * 1e6).max(0.);
            let integral = if z == 0. { u } else { (z * u).sin() / z };
            let expected = sign * (-u).exp() * (1. + integral);
            assert!(
                (actual - expected).abs() < 1e-3 * expected.abs(),
                "at {time}: {actual} vs {expected}"
            );
        }
    }
}

#[test]
fn a_short_damped_burst_does_not_limit_the_rest_of_a_long_run() {
    // Cover a million carrier cycles, but the source dies away after only
    // a few cycles. The decay interval is shorter than the controller floor.
    let samples =
        trace("V1 out 0 SIN(0 1u 1G 0 1G 90)\nR1 out 0 1k\nV2 slow 0 SIN(0 1u 1k)\n.tran 1m 1m");
    assert!(
        samples.len() < 10_000,
        "unexpected step count {}",
        samples.len()
    );
    assert_eq!(samples.last().unwrap().0, 1e-3);
    assert!(samples.iter().any(|&(t, v)| t < 1e-9 && v < -0.5e-6));
    for pair in samples.windows(2).take_while(|w| w[0].0 < 5e-9) {
        assert!(pair[1].0 - pair[0].0 < 15e-12);
    }
    // The undamped source must keep its own bound after the burst expires.
    assert!(samples.windows(2).all(|w| w[1].0 - w[0].0 < 15e-6));
}

#[test]
fn constant_and_inactive_sources_need_no_decay_sampling() {
    let circuit = parse_netlist(
        "V1 a 0 SIN(1 0 1G 0 1G 90)\nV2 b 0 SIN(1 1 0 0 1G 0)\n\
         V3 c 0 SIN(1 1 1G -1 1G 90)\nV4 d 0 SIN(1 1 1G 2 1G 90)\n\
         V5 e 0 SIN(1 1 1G -50u 1Meg 90)",
    )
    .unwrap();
    let result = TransientAnalysis::new(1., 0.1).run(&circuit).unwrap();
    assert!(result.time_points.len() < 10);
}
