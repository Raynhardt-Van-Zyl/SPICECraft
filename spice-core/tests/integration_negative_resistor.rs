//! A negative resistor delivers power. Expected values are the closed form.
use spice_core::engine::{real_node_value, AnalysisRequest, RunOutput, SimulationSession};

const DIVIDER: &str = "* t\nV1 a 0 1 AC 1\nR1 a b 1k\nR2 b 0 -3k\n";

fn sessions(deck: &str) -> [SimulationSession; 2] {
    [
        SimulationSession::from_netlist_strict(deck, "t.cir").unwrap(),
        SimulationSession::from_netlist(deck).unwrap(),
    ]
}

fn errors(deck: &str) -> [String; 2] {
    [
        SimulationSession::from_netlist_strict(deck, "t.cir"),
        SimulationSession::from_netlist(deck),
    ]
    .map(|session| {
        let error = match session {
            Ok(mut session) => session.run(AnalysisRequest::Infer).map(drop).unwrap_err(),
            Err(error) => error,
        };
        error.to_string()
    })
}

fn bias(session: &mut SimulationSession) -> f64 {
    let RunOutput::OperatingPoint { voltages, .. } = session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected an operating point");
    };
    real_node_value(session.circuit(), &voltages, "b").unwrap()
}

#[test]
fn the_sign_changes_the_bias_in_every_form() {
    for deck in [
        format!("{DIVIDER}.op\n"),
        "* t\n.param r=-3k\nV1 a 0 1\nR1 a b 1k\nR2 b 0 {r}\n.op\n".into(),
        "* t\nV1 a 0 1\nR1 a b 1k\nR2 b 0 -3k TC=0\n.op\n".into(),
        "* t\nV1 a 0 1\nR1 a b 1k\nX1 b 0 load r=-3k\n.subckt load p n r=1\nR2 p n {r}\n.ends\n.op\n"
            .into(),
    ] {
        for mut session in sessions(&deck) {
            let actual = bias(&mut session);
            assert!((actual - 1.5).abs() < 1e-7, "{actual}\n{deck}");
        }
    }
    // R(127 °C) = -3k * 1.1.
    let deck = "* t\nV1 a 0 1\nR1 a b 1k\nR2 b 0 -3k TC=1m\n.temp 127\n.op\n";
    for mut session in sessions(deck) {
        let actual = bias(&mut session);
        assert!((actual - 3.3 / 2.3).abs() < 1e-7, "{actual}");
    }
}

#[test]
fn ac_and_transient_results_keep_the_sign() {
    // The resistance at b is 1k || -3k = 1.5k.
    let deck = format!("{DIVIDER}C1 b 0 1u\n.ac lin 1 100 100\n");
    let expected = 1.5 / 1f64.hypot(2. * std::f64::consts::PI * 100. * 1.5e-3);
    for mut session in sessions(&deck) {
        let RunOutput::Ac { results, .. } = session.run(AnalysisRequest::Infer).unwrap() else {
            panic!("expected AC data");
        };
        let b = session.circuit().get_node_index("b").unwrap() - 1;
        let actual = results[0].voltages[b].norm();
        assert!((actual - expected).abs() < 1e-7, "{actual} {expected}");
    }
    let deck = "* t\nV1 a 0 1\nR1 a b 1k\nR2 b 0 -3k\nC1 b 0 1u IC=0\n.tran 5u 3m UIC\n";
    for mut session in sessions(deck) {
        let RunOutput::Transient { result, .. } = session.run(AnalysisRequest::Infer).unwrap()
        else {
            panic!("expected transient data");
        };
        let b = session.circuit().get_node_index("b").unwrap() - 1;
        for (time, actual) in result.node_voltage(b + 1) {
            let expected = 1.5 * -(-time / 1.5e-3).exp_m1();
            assert!(
                (actual - expected).abs() < 1e-4,
                "{time}: {actual} {expected}"
            );
        }
    }
}

#[test]
fn a_run_from_initial_conditions_resolves_fast_modes() {
    // TSTEP is longer than the time constants, so the run has to choose its
    // first steps from the circuit. The ideal capacitor sees 1k || R2.
    for (load, stop) in [(-100e3, 5e-6), (-3e3, 5e-6), (-500., 5e-6), (-400., 5e-6)] {
        let resistance = 1e3 * load / (1e3 + load);
        let deck = format!(
            "* t\nV1 a 0 1\nR1 a b 1k\nR2 b 0 {load}\nC1 b 0 1n IC=0\n.tran 1u {stop} UIC\n"
        );
        for mut session in sessions(&deck) {
            let RunOutput::Transient { result, .. } = session.run(AnalysisRequest::Infer).unwrap()
            else {
                panic!("expected transient data");
            };
            let b = session.circuit().get_node_index("b").unwrap();
            let gain = resistance / 1e3;
            for (time, actual) in result.node_voltage(b) {
                let expected = -gain * (-time / (resistance * 1e-9)).exp_m1();
                assert!(
                    (actual - expected).abs() < 2e-3 * expected.abs().max(gain.abs()),
                    "{load} at {time}: {actual} {expected}"
                );
            }
        }
    }
    // Two capacitors behind equal resistors. The sum of the voltages sees
    // 1 / (1k || -3k) and the difference 2/500 more.
    let deck = "* t\nI1 0 a 1m\nR1 a 0 1k\nR2 a 0 -3k\nC1 a 0 1n IC=0\nR3 a b 500\n\
        R4 b 0 1k\nR5 b 0 -3k\nC2 b 0 1n IC=0\n.tran 1u 5u UIC\n";
    for mut session in sessions(deck) {
        let RunOutput::Transient { result, .. } = session.run(AnalysisRequest::Infer).unwrap()
        else {
            panic!("expected transient data");
        };
        let mode = |conductance: f64, time: f64| {
            -1e-3 / conductance * (-time * conductance / 1e-9).exp_m1()
        };
        let (slow, fast) = (1. / 1.5e3, 1. / 1.5e3 + 2. / 500.);
        for (name, sign) in [("a", 1.), ("b", -1.)] {
            let node = session.circuit().get_node_index(name).unwrap();
            for (time, actual) in result.node_voltage(node) {
                let expected = 0.5 * (mode(slow, time) + sign * mode(fast, time));
                assert!(
                    (actual - expected).abs() < 3e-3,
                    "{name} {time}: {actual} {expected}"
                );
            }
        }
    }
}

#[test]
fn sweeps_accept_either_sign_but_not_zero() {
    // The grid replaces the value of the card, also a placeholder of zero.
    for card in ["-3k", "3k", "0"] {
        let deck = format!("* t\nV1 a 0 1\nR1 a b 1k\nR2 b 0 {card}\n");
        for mut session in sessions(&format!("{deck}.dc R2 2k -2k -1.6k\n")) {
            let RunOutput::DcSweep { result, .. } = session.run(AnalysisRequest::Infer).unwrap()
            else {
                panic!("expected a sweep");
            };
            let b = session.circuit().get_node_index("b").unwrap() - 1;
            assert_eq!(result.node_voltages.len(), 3);
            for (row, expected) in result.node_voltages.iter().zip([2. / 3., 2. / 7., 6.]) {
                assert!((row[b] - expected).abs() < 1e-7, "{} {expected}", row[b]);
            }
        }
    }
    for mut session in sessions(&format!("{DIVIDER}.dc R2 -4k -2k 1k\n")) {
        let RunOutput::DcSweep { result, .. } = session.run(AnalysisRequest::Infer).unwrap() else {
            panic!("expected a sweep");
        };
        let b = session.circuit().get_node_index("b").unwrap() - 1;
        for (row, expected) in result.node_voltages.iter().zip([4. / 3., 1.5, 2.]) {
            assert!((row[b] - expected).abs() < 1e-7, "{} {expected}", row[b]);
        }
    }
    let deck = "* t\n.param r=1k\nV1 a 0 1\nR1 a b 1k\nR2 b 0 {r}\n.op\n";
    let with_tc = deck.replace("{r}", "{r} TC=0");
    let steps = [deck, &with_tc].map(|deck| format!("{deck}.step param r list 1k -3k\n"));
    for mut session in steps.iter().flat_map(|deck| sessions(deck)) {
        let RunOutput::ParameterSweep { result, .. } = session.run(AnalysisRequest::Infer).unwrap()
        else {
            panic!("expected a parameter sweep");
        };
        let b = session.circuit().get_node_index("b").unwrap() - 1;
        for (row, expected) in result.node_voltages.iter().zip([0.5, 1.5]) {
            assert!((row[b] - expected).abs() < 1e-7, "{} {expected}", row[b]);
        }
    }
    for (deck, reason) in [
        (
            format!("{deck}.step param r list 1k 0\n"),
            "must not be zero",
        ),
        (
            format!("{with_tc}.step param r list 1k 0\n"),
            "must not be zero",
        ),
        (format!("{DIVIDER}.dc R2 2k -2k -1k\n"), "'R2' of 0.0 Ω"),
        // The scale 1 - 0.02 * 100 is negative at 127 °C.
        (
            "* t\nV1 a 0 1\nR1 a b 1k\nR2 b 0 -3k TC=-20m\n.temp 127\n.op\n".into(),
            "same sign",
        ),
        ("* t\nV1 a 0 1\nR1 a 0 0\n.op\n".into(), "nonzero"),
    ] {
        for error in errors(&deck) {
            assert!(error.contains(reason), "{error}\n{deck}");
        }
    }
}

#[test]
fn undefined_uses_of_a_negative_value_are_refused() {
    for error in errors(&format!("{DIVIDER}.noise v(b) V1 lin 1 100 100\n")) {
        assert!(
            error.contains("'R2'") && error.contains("thermal noise"),
            "{error}"
        );
    }
    for card in ["C1 b 0 -1u", "L1 b 0 -1u", "C1 b 0 -1u IC=1"] {
        for error in errors(&format!("{DIVIDER}{card}\n.op\n")) {
            let name = &card[..2];
            assert!(
                error.contains(name) && error.contains("nonnegative"),
                "{error}"
            );
        }
    }
}

#[test]
fn a_draw_that_reverses_a_resistor_fails() {
    use spice_core::analysis::MonteCarloAnalysis;
    for deck in [DIVIDER.replace("-3k", "3k"), DIVIDER.into()] {
        let mut session = SimulationSession::from_netlist(&deck).unwrap();
        let study = |tolerance| {
            MonteCarloAnalysis::new()
                .with_runs(200)
                .with_tolerance(tolerance)
        };
        let run = session.run_seeded_monte_carlo(&study(0.05), "b", None, 7);
        assert!(run.is_ok(), "{}", run.err().unwrap());
        let error = session.run_seeded_monte_carlo(&study(1.5), "b", None, 7);
        let error = error.err().unwrap().to_string();
        assert!(error.contains("reverses the sign"), "{error}");
    }
}
