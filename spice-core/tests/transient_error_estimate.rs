//! What a run reports about the errors of its steps. The unit tests of the estimate compare
//! single steps with exact curves.
use spice_core::{
    analysis::{
        TransientAnalysis, TransientSample, TransientStartup, TransientStepCounts,
        TransientStepError,
    },
    engine::{AnalysisRequest, SimulationSession},
};
use std::ops::ControlFlow::{Break, Continue};

fn run(deck: &str) -> (TransientStepCounts, SimulationSession) {
    let session = SimulationSession::from_netlist(deck).unwrap();
    let mut counts = TransientStepCounts::default();
    let request = AnalysisRequest::infer_from_specs(session.analyses());
    let flow = session.visit_transient_with_counts(request, &mut counts, |_| Ok(Continue(())));
    assert!(flow.unwrap().is_continue());
    (counts, session)
}

fn ratio(error: Option<TransientStepError>) -> f64 {
    error.map_or(0.0, |error| error.ratio())
}

/// Run with equal steps.
fn run_grid(deck: &str, step: f64, stop: f64) -> (TransientStepCounts, SimulationSession) {
    let session = SimulationSession::from_netlist(deck).unwrap();
    let mut counts = TransientStepCounts::default();
    let mut analysis = TransientAnalysis::new(stop, step);
    analysis.timestep_controller.min_timestep = step;
    analysis.timestep_controller.max_timestep = step;
    let start = TransientStartup::OperatingPoint;
    let flow =
        analysis.visit_window_with_counts(session.circuit(), 0., None, start, &mut counts, |_| {
            Ok(Continue(()))
        });
    assert!(flow.unwrap().is_continue());
    (counts, session)
}

/// Require that no step has an error near its limit.
fn assert_small(deck: &str) {
    require_small(deck, run(deck));
}

fn require_small(deck: &str, (counts, session): (TransientStepCounts, SimulationSession)) {
    for error in [counts.integration_error, counts.line_error] {
        let name = error.map(|error| error.name(session.circuit()));
        assert!(ratio(error) < 0.5, "{deck}: {name:?} {counts:?}");
    }
    assert_eq!(counts.steps_above_limit, 0);
}

#[test]
fn the_line_error_of_a_sine_needs_no_storage() {
    // A step of 10 us loses at most (2 pi 1 kHz)^2 h^2/8 = 493 uV of 1 V. A few lines of Python
    // with the rule for the limit give the largest ratios.
    let deck = "V1 in 0 SIN(0 1 1k)\nR1 in out 1k\nR2 out 0 3k";
    for (step, expected) in [(10e-6, 0.7280), (5e-6, 0.2815)] {
        let (counts, session) = run_grid(deck, step, 5e-3);
        let error = counts.line_error.unwrap();
        assert!((error.ratio() / expected - 1.0).abs() < 1e-3, "{error:?}");
        assert_eq!(error.name(session.circuit()), "V(in)");
        assert_eq!(counts.integration_error, None);
        assert_eq!(counts.steps_above_limit, 0);
        assert_eq!(counts.steps_checked, counts.accepted);
    }
}

#[test]
fn lines_and_jumps_of_sources_are_no_errors() {
    let divider = "R1 a b 1k\nR2 b 0 1k\n.tran 1u 100u 0 1u";
    for source in [
        // Corners in a circuit without storage.
        "PWL(0 0 10.3u 5 20u -5 50u 0)",
        "PULSE(0 5 5u 3u 7u 11u 40u)",
        // Jumps with a sample on each side, and one that starts the run.
        "PULSE(0 5 5u 0 0 11u 40u)",
        "PULSE(0 5 0 0 0 11u 40u)",
        // The sample at a repeated point has the value before the jump.
        "PWL(0 1 10u 1 10u 5 30u 5 30u 0)",
        "PWL(0 5 0 0 30u 0)",
    ] {
        assert_small(&format!("V1 a 0 {source}\n{divider}"));
    }
    // A step that ends in a jump is not checked.
    let (counts, _) = run(&format!("V1 a 0 PULSE(0 5 5u 0 0 11u 40u)\n{divider}"));
    let unchecked = counts.accepted - counts.steps_checked;
    assert!((1..20).contains(&unchecked), "{counts:?}");
    // With storage, the slow capacitor hides nothing at the node of the source.
    for source in ["PULSE(0 5 5u 3u 7u 11u 40u)", "PULSE(0 5 5u 0 0 11u 40u)"] {
        assert_small(&format!(
            "V1 a 0 {source}\nR1 a b 1k\nC1 b 0 100u\n.tran .1u 100u 0 .1u"
        ));
    }
}

#[test]
fn a_switch_transition_is_no_error() {
    for (model, load) in [("", "C1 b 0 100u"), ("VH=.2", "R3 b 0 1meg")] {
        let deck = format!(
            "V1 c 0 PWL(0 0 100u 5)\nV2 a 0 5\nR1 a b 1k\nS1 b d c 0 SM\nR2 d 0 1k\n{load}\n\
             .model SM SW(VT=2.503 RON=1 ROFF=1meg {model})\n.tran 1u 100u 0 1u"
        );
        assert_small(&deck);
    }
}

#[test]
fn a_run_from_zero_begins_with_the_solution() {
    // All nodes jump from 0 V to their values.
    let session = SimulationSession::from_netlist("V1 a 0 5\nR1 a b 1k\nR2 b 0 1k").unwrap();
    let mut counts = TransientStepCounts::default();
    let analysis = TransientAnalysis::new(1e-3, 1e-5);
    let circuit = session.circuit();
    let zero = TransientStartup::Zero;
    let mut run = || {
        let visit = |_: TransientSample<'_>| Ok(Continue(()));
        let flow = analysis.visit_window_with_counts(circuit, 0., None, zero, &mut counts, visit);
        assert!(flow.unwrap().is_continue());
        counts
    };
    let first = run();
    assert!(ratio(first.line_error) < 1e-6, "{first:?}");
    // The next run starts with new counts.
    assert_eq!(run(), first);
}

#[test]
fn the_second_step_checks_the_first_one() {
    // The first Euler step is as long as the time constant: 2.5 V instead of 1.84 V.
    for source in ["V1 v 0 0", "V1 v 0 PWL(0 1 1 1)"] {
        let deck = format!(
            "{source}\nC1 a 0 10n IC=5\nR1 a 0 1k\nD1 0 a DM\n.model DM D\n.tran 10u 1m 0 10u uic"
        );
        let session = SimulationSession::from_netlist(&deck).unwrap();
        let mut counts = TransientStepCounts::default();
        let request = AnalysisRequest::infer_from_specs(session.analyses());
        let mut times = Vec::new();
        let flow = session.visit_transient_with_counts(request, &mut counts, |sample| {
            times.push(sample.time);
            Ok(if times.len() == 3 {
                Break(())
            } else {
                Continue(())
            })
        });
        assert!(flow.unwrap().is_break());
        let error = counts.integration_error.unwrap();
        assert_eq!(error.time(), times[1], "{source}");
        assert_eq!(error.name(session.circuit()), "C1");
        assert!((30.0..500.0).contains(&error.ratio()), "{error:?}");
        assert_eq!(counts.steps_above_limit, 2);
    }
}

#[test]
fn a_first_step_after_a_jump_at_time_zero_is_checked() {
    // The first step after the PULSE ends at 0.5 V instead of 0.632 V, the one after the PWL
    // source at 9.901 mV instead of 9.950 mV. The node of the source has no error.
    let rc = "R1 a b 1k\nC1 b 0 1n\n.tran 1u 10u";
    for (source, time, ratios) in [
        ("PULSE(0 1 0 0 0 1 2)", 1e-6, 150.0..350.0),
        ("PWL(0 0 0 1)", 1e-8, 2.0..5.0),
    ] {
        let (counts, session) = run(&format!("V1 a 0 {source}\n{rc}"));
        let error = counts.integration_error.unwrap();
        assert_eq!(error.time(), time, "{source}");
        assert!(ratios.contains(&error.ratio()), "{error:?}");
        for error in [error, counts.line_error.unwrap()] {
            assert_eq!(error.name(session.circuit()), "C1", "{source}");
        }
    }
}

#[test]
fn a_stored_value_that_jumps_with_its_source_is_no_error() {
    let ideal = "V1 a 0 PWL(0 0 10u 0 10u 5)";
    let slow = ".tran 1u 100u";
    let model = ".model NM NMOS(LEVEL=1 VTO=1 KP=100u CGSO=1n)";
    for deck in [
        format!("{ideal}\nC1 a b 1n\nC2 b 0 1n\nR1 b 0 1meg\n{slow}"),
        format!("{ideal}\nC1 a b 1p\nC2 b 0 1n\nR1 b 0 1meg\n{slow}"),
        format!("{ideal}\nR1 a 0 1k\nC1 a 0 1n\n{slow}"),
        format!("V1 a 0 PULSE(0 5 0 0 0 1 2)\nC1 a b 1n\nC2 b 0 1n\nR1 b 0 1meg\n{slow}"),
        format!("V1 a 0 PULSE(0 5 10u 0 0 1 2)\nC1 a b 1n\nC2 b 0 1n\nR1 b 0 1meg\n{slow}"),
        format!(
            "V1 g 0 PULSE(0 5 0 0 0 1u 2u)\nV2 v 0 5\nR1 v d 1k\nM1 d g 0 0 NM W=10u L=1u\n\
             {model}\n.tran 1n 1u 0 1n"
        ),
        // The voltage of the inductor jumps at each corner.
        "I1 0 a PWL(0 0 10u 0 20u 5m 30u 5m)\nL1 a b 1m\nR1 b 0 1k\n.tran 1u 100u 0 .1u".into(),
    ] {
        assert_small(&deck);
    }
    // The first sample after this jump has the impulse of the inductor in V(a), an error of the
    // sample. The current is right.
    let deck = "I1 0 a PWL(0 0 10u 0 10u 5m)\nL1 a b 1m\nR1 b 0 1k\n.tran 1u 100u 0 .1u";
    let (counts, session) = run(deck);
    assert!(ratio(counts.integration_error) < 0.5, "{counts:?}");
    let error = counts.line_error.unwrap();
    assert_eq!(error.name(session.circuit()), "V(a)");
}

#[test]
fn a_part_of_a_step_that_follows_a_jump_is_an_error() {
    // The divider jumps to 2.5 V, and decays with 1 us. The first step takes 90 ns.
    let deck = "V1 a 0 PWL(0 0 10u 0 10u 5)\nC1 a b 1n\nC2 b 0 1n\nR1 b 0 500\n.tran 1u 100u 0 1u";
    let (counts, _) = run(deck);
    let error = counts.integration_error.unwrap();
    assert!((1.0..10.0).contains(&error.ratio()), "{error:?}");
    assert!((error.time() / 10.09e-6 - 1.0).abs() < 1e-6, "{error:?}");
}

#[test]
fn an_edge_that_the_solver_delays_is_no_error() {
    // Very short steps at the edge at 380 ns fail with one of these saturated transistors.
    for card in [
        "IS=1.8E-14 BF=400 VAF=80 IKF=.1 ISE=5E-14 NE=1.46 BR=35.5 CJE=1.3E-11 CJC=4E-12 \
         TF=6.4E-10 TR=5.07E-8",
        "IS=6.7E-15 BF=416 VAF=74 IKF=.066 ISE=6.7E-15 NE=1.26 BR=.74 CJE=4.5E-12 \
         CJC=3.6E-12 TF=3E-10 TR=2.4E-7",
    ] {
        let (counts, _) = run(&format!(
            "Vcc vcc 0 9\nVin in 0 PULSE(0 5 120n 10n 10n 240n 5u)\n\
             Vg g 0 PULSE(0 5 380n 0 0 1u 5u)\nCG g 0 1n\nRG g b 10k\nRB in b 1k\n\
             RL vcc c 470\nQ1 c1 b1 e1 QX\nRB1 b b1 1\nRC1 c c1 .3\nRE1 e1 0 .5\n\
             .model QX NPN({card})\n.tran 5n 700n 0 5n"
        ));
        assert!(ratio(counts.line_error) < 50.0, "{counts:?}");
    }
}

#[test]
fn a_junction_that_loses_its_capacitance_has_a_bounded_error() {
    let deck = "V1 a 0 PULSE(5 -5 1u 10n 10n 5u 10u)\nR1 a b 1k\nD1 b 0 DM\n\
                .model DM D(IS=1e-14 TT=5n)\n.tran 10n 10u";
    let (counts, _) = run(deck);
    let error = counts.integration_error.unwrap();
    assert!(error.ratio() < 50.0, "{error:?}");
    // The voltage falls by 5 V in one step.
    let line = ratio(counts.line_error);
    assert!((50.0..2000.0).contains(&line), "{counts:?}");

    // Here the diode turns off in the Euler step after a jump.
    let (counts, _) = run("V1 a 0 PWL(0 5 1u 5 1u -5)\nR1 a b 1k\nD1 b 0 DM\n\
                           .model DM D(IS=1e-14 TT=5n)\n.tran 10n 10u");
    let error = counts.integration_error.unwrap();
    assert_eq!(error.time(), counts.line_error.unwrap().time());
    assert!((1.0..100.0).contains(&error.ratio()), "{error:?}");
}

#[test]
fn a_part_that_settles_in_the_private_steps_is_a_jump() {
    // The first step takes 90 ns. The estimate must see a time constant of 9 ps, although the
    // error is only 0.1 of its limit, but not one of 0.9 ps.
    for (farads, ratios) in [("9f", 10.0..25.0), (".9f", 0.0..0.5)] {
        let (counts, _) = run(&format!(
            "V1 a 0 PWL(0 0 10u 0 10u 5)\nR1 a b 1k\nC1 b 0 {farads}\n.tran 1u 100u"
        ));
        assert!(
            ratios.contains(&ratio(counts.integration_error)),
            "{farads} {counts:?}"
        );
    }
}

#[test]
fn a_blocking_diode_without_depletion_capacitance_has_a_finite_error() {
    let deck = "V1 a 0 SIN(-1 1 100k)\nR1 a b 1k\nD1 b 0 DM\n.model DM D(IS=1e-12 TT=20n)";
    let (counts, session) = run_grid(deck, 20e-9, 20e-6);
    assert!(counts.integration_error.is_some());
    require_small(deck, (counts, session));
}

#[test]
fn points_on_a_straight_line_keep_the_history() {
    // One step between two points. The capacitor follows with 5 us.
    let points: String = (0..=50).map(|i| format!(" {i}u {i}")).collect();
    let (counts, _) = run(&format!(
        "V1 a 0 PWL({points})\nR1 a b 1k\nC1 b 0 5n\n.tran 1u 50u 0 1u"
    ));
    assert!(ratio(counts.integration_error) > 100.0, "{counts:?}");
}

#[test]
fn the_estimate_changes_no_sample() {
    for deck in [
        "V1 a 0 PULSE(0 5 1u 1u 0 5u 20u)\nR1 a b 1k\nC1 b 0 1n\nD1 b c DM\nL1 c 0 1u\n\
         .model DM D(CJO=2p TT=5n RS=1)\n.tran 100n 3u",
        "V1 a 0 SIN(0 5 100k)\nR1 a b 1k\nS1 b 0 a 0 SM\nC1 b 0 1n\n\
         .model SM SW(VT=1 VH=.2)\n.tran 100n 3u uic",
    ] {
        let session = SimulationSession::from_netlist(deck).unwrap();
        let request = || AnalysisRequest::infer_from_specs(session.analyses());
        let mut samples = [Vec::new(), Vec::new()];
        let [plain, counted] = &mut samples;
        let _ = session
            .visit_transient(request(), |sample| {
                plain.push((sample.time, sample.voltages.to_vec()));
                Ok(Continue(()))
            })
            .unwrap();
        let mut counts = TransientStepCounts::default();
        let _ = session
            .visit_transient_with_counts(request(), &mut counts, |sample| {
                counted.push((sample.time, sample.voltages.to_vec()));
                Ok(Continue(()))
            })
            .unwrap();
        assert_eq!(plain, counted);
        assert_eq!(counts.accepted + 1, counted.len());
        assert!(counts.line_error.is_some());
    }
}

#[test]
fn a_junction_charge_has_the_error_of_a_capacitor() {
    // Two blocking junctions with constant capacitances.
    let found = |device: &str| {
        let (counts, session) = run(&format!(
            "V1 a 0 PULSE(0 -5 1n 1n 1n 1 2)\nR1 a b 1k\n{device}\n.tran .2n 40n"
        ));
        let error = counts.integration_error.unwrap();
        (error.name(session.circuit()), error.time(), error.ratio())
    };
    let (_, time, expected) = found("C1 b 0 4p");
    assert!(expected > 0.1, "{expected}");
    let (name, junction_time, ratio) =
        found("Q1 0 b 0 QM\n.model QM NPN(IS=1e-20 CJE=2p MJE=0 CJC=2p MJC=0)");
    assert_eq!(name, "Q1");
    assert!(
        (junction_time / time - 1.0).abs() < 1e-3,
        "{junction_time} {time}"
    );
    assert!((ratio / expected - 1.0).abs() < 0.01, "{ratio} {expected}");
}

#[test]
fn the_series_resistance_of_a_diode_acts_like_a_resistor() {
    let found = |device: &str| {
        let deck = format!("V1 a 0 PULSE(0 -5 1n 1n 1n 1 2)\nR1 a b 10\n{device}");
        let (counts, session) = run_grid(&deck, 0.2e-9, 40e-9);
        let error = counts.integration_error.unwrap();
        assert_eq!(error.name(session.circuit()), "D1");
        error.ratio()
    };
    let expected = found("R2 b c 1k\nD1 c 0 DM\n.model DM D(IS=1e-20 CJO=4p)");
    let ratio = found("D1 b 0 DM\n.model DM D(IS=1e-20 CJO=4p RS=1k)");
    assert!((ratio / expected - 1.0).abs() < 0.01, "{ratio} {expected}");
}

#[test]
fn an_edge_without_a_sample_before_it_is_no_error() {
    // For some of these currents, the solver goes back to the sample before the last one and
    // then steps over the whole edge.
    let mut completed = 0;
    for part in 0..10 {
        let session = SimulationSession::from_netlist(&format!(
            "Vcc vc 0 9\nVin i 0 PULSE(-1 9 1.3u 0 0 5u 10u)\nRb i b 1k\nR1 vc q 8200\n\
             Q1 x q b QN\nQ2 y x z QN\nR2 vc y 1800\nR3 z 0 1k\nQ3 o z 0 QN\nR4 vc p 130\n\
             Q4 p y w QN\nD1 w o D1\nRl o 0 3300\n.model QN NPN(IS={:e} BF=100)\n\
             .model D1 D(IS=1e-14)\n.tran 500n 40u",
            1e-14 * (1.0 + 1e-9 * f64::from(part))
        ))
        .unwrap();
        let request = AnalysisRequest::infer_from_specs(session.analyses());
        let mut counts = TransientStepCounts::default();
        let run = session.visit_transient_with_counts(request, &mut counts, |_| Ok(Continue(())));
        completed += usize::from(run.is_ok());
        assert!(ratio(counts.line_error) < 0.5, "{part}: {counts:?}");
    }
    assert!(completed > 4, "{completed}");
}

#[test]
fn a_constant_source_does_not_hide_the_first_step() {
    let deck = "V1 a 0 PWL(0 1 1 1)\nR1 a 0 1k\nV2 b 0 SIN(0 5 100k 0 0 90)\nR2 b 0 1k\n\
                .tran 1u 20u 0 1u";
    let (counts, _) = run(deck);
    let error = counts.line_error.unwrap();
    // The run begins at a peak, where the recent range is still small. Its second step is the
    // worst, and the third comes at 80 ns.
    assert!(error.time() < 60e-9, "{error:?}");
}

#[test]
fn a_run_without_changes_has_no_error() {
    let (counts, _) = run("V1 a 0 5\nR1 a b 1k\nC1 b 0 1n\n.tran 1u 10u");
    assert!(ratio(counts.integration_error) < 1e-6);
    assert!(ratio(counts.line_error) < 1e-6);
    assert_eq!(counts.steps_above_limit, 0);
}
