use spice_core::engine::{AnalysisRequest, RunOutput, SimulationSession};

fn trace(deck: &str) -> Vec<(f64, f64)> {
    let mut session = SimulationSession::from_netlist(deck).unwrap();
    let d = session.circuit().get_node_index("d").unwrap();
    let RunOutput::Transient { result, .. } = session.run(AnalysisRequest::Infer).unwrap() else {
        panic!("expected a transient")
    };
    assert!(result.time_points.windows(2).all(|pair| pair[0] < pair[1]));
    result.node_voltage(d)
}

#[test]
fn mos_gate_ramps_match_pwl_and_integrated_saturation_current() {
    for (model, sign) in [("NMOS", 1.), ("PMOS", -1.)] {
        for (delay, stop, hold) in [("0", "1u", ""), ("1u", "2u", "1u 0")] {
            let drain = |waveform: String| {
                let deck = format!(
                    "VG g 0 {waveform}\nC1 d 0 100p\nM1 d g 0 0 m W=10u L=1u\n\
                     .model m {model}(LEVEL=1 KP=100u VTO={sign} LAMBDA=0 IS=0)\n\
                     .IC V(d)={}\n.TRAN 1u {stop}\n",
                    5. * sign
                );
                trace(&deck).last().unwrap().1
            };
            let pulse = drain(format!("PULSE(0 {} {delay} 1u 1u 2u 10u)", 2. * sign));
            let pwl = drain(format!("PWL(0 0 {hold} {stop} {})", 2. * sign));
            // During the last 0.5 µs, overdrive rises from 0 to 1 V.
            // Integral of Id = 0.5 mA * (t / 0.5 µs)^2 gives 83.33 pC.
            let expected = sign * (5. - 0.5e-3 * 0.5e-6 / (3. * 100e-12));
            assert!(
                (pulse - expected).abs() < 2e-5,
                "{model} delay={delay}: {pulse}"
            );
            assert!((pulse - pwl).abs() < 2e-5, "{pulse} vs {pwl}");
        }
    }
}

#[test]
fn a_current_ramp_clipped_before_its_first_corner_preserves_charge() {
    let samples = trace("I1 0 d PULSE(0 1m 0 1u 1u 2u 10u)\nC1 d 0 1n\n.TRAN 1u 250n\n");
    let &(stop, voltage) = samples.last().unwrap();
    assert!((stop - 250e-9).abs() < 1e-20);
    // The current has only reached 0.25 mA. Allow the default 0.1% startup error.
    let expected = 0.5 * 0.25e-3 * stop / 1e-9;
    assert!((voltage - expected).abs() < 1.01e-3 * expected, "{voltage}");
}

#[test]
fn small_repeated_current_ramps_resolve_both_slopes_and_the_partial_final_fall() {
    // The entire voltage swing is below the controller's absolute tolerance.
    let samples = trace("I1 0 d PULSE(0 10n 1u 1u 2u 1u 6u)\nC1 d 0 1u\n.TRAN 2u 10u\n");
    for (start, end) in [(1., 2.), (3., 5.), (7., 8.), (9., 10.)] {
        let middle = (start + end) * 0.5e-6;
        assert!(
            samples.iter().any(|(t, _)| (t - middle).abs() < 0.1e-6),
            "no interior sample during {start}–{end} µs"
        );
    }
    // Full pulse area is 2.5 µs at 10 nA. The next rise, plateau and
    // half-fall contribute another 0.5 + 1 + 0.75 µs at the same current.
    let voltage = samples.last().unwrap().1;
    assert!((voltage - 47.5e-9).abs() < 1e-12, "{voltage}");
}
