//! Very short steps with a saturated transistor whose stored charge sits behind small resistors.
//!
//! The solver takes steps down to 1e-22 s where a threshold switch changes, edges of two
//! sources meet or the saved window starts or ends beside an edge. The charge gives currents there whose rounding moves the voltages by more than
//! the tolerance.
use spice_core::engine::{AnalysisRequest, RunOutput, SimulationSession};
use std::ops::ControlFlow::Continue;

const CARDS: [&str; 2] = [
    "IS=1.8E-14 BF=400 VAF=80 IKF=.1 ISE=5E-14 NE=1.46 BR=35.5 CJE=1.3E-11 CJC=4E-12 TF=6.4E-10 TR=5.07E-8",
    "IS=6.7E-15 BF=416 VAF=74 IKF=.066 ISE=6.7E-15 NE=1.26 BR=.74 CJE=4.5E-12 CJC=3.6E-12 TF=3E-10 TR=2.4E-7",
];
// Rise and fall time of the input and end of the run, in seconds.
const EDGE: f64 = 20e-9;
const STOP: f64 = 0.65e-6;

/// Return the times and the voltages at one node of two inverters in a row.
fn run(card: &str, switch: &str, node: &str) -> (Vec<f64>, Vec<f64>) {
    let deck = format!(
        "Vcc vcc 0 9\nVin in 0 PULSE(0 5 100n {EDGE} {EDGE} 400n 1u)\nRB in b 1k\nRL vcc c 470\n\
         Q1 c1 b1 e1 QX\nRB1 b b1 .56\nRC1 c c1 .25\nRE1 e1 0 .6\n\
         RD c d 3k\nRM vcc m 900\n\
         Q2 c2 b2 e2 QX\nRB2 d b2 .56\nRC2 m c2 .25\nRE2 e2 0 .6\n\
         .model QX NPN({card})\n{switch}.tran 5n {STOP}\n"
    );
    trace(&deck, node)
}

fn trace(deck: &str, node: &str) -> (Vec<f64>, Vec<f64>) {
    let mut session = SimulationSession::from_netlist(deck).unwrap();
    let output = session.run(AnalysisRequest::Infer);
    let RunOutput::Transient { result, nodes, .. } =
        output.unwrap_or_else(|error| panic!("{error}\n{deck}"))
    else {
        panic!("expected a transient trace")
    };
    let column = nodes.iter().position(|name| name == node).unwrap();
    let values = result.voltages.iter().map(|row| row[column]).collect();
    (result.time_points, values)
}

/// The voltage on the straight lines through the samples.
fn at((times, values): &(Vec<f64>, Vec<f64>), time: f64) -> f64 {
    let end = times
        .partition_point(|&t| t < time)
        .clamp(1, times.len() - 1);
    let part = (time - times[end - 1]) / (times[end] - times[end - 1]);
    values[end - 1] + part * (values[end] - values[end - 1])
}

#[test]
fn an_unrelated_switch_does_not_stop_or_change_saturated_transistors() {
    for card in CARDS {
        let alone = run(card, "", "m");
        for (threshold, band) in [(0.88, "VH=.05"), (3.48, "")] {
            let switch = format!(
                "S1 z 0 in 0 SM\nRZ vcc z 1k\n.model SM SW(VT={threshold} {band} RON=1 ROFF=1meg)\n"
            );
            let beside = run(card, &switch, "m");
            let points = 1300;
            let mean = (0..=points)
                .map(|i| STOP * f64::from(i) / f64::from(points))
                .map(|time| (at(&alone, time) - at(&beside, time)).abs())
                .sum::<f64>()
                / f64::from(points);
            assert!(mean < 2e-3, "{card} {threshold}: {mean} V");
            assert!(
                beside.0.len() < 4 * alone.0.len(),
                "{} samples",
                beside.0.len()
            );

            // The switch still closes where the ramp passes the upper limit.
            let limit = threshold + band.trim_start_matches("VH=").parse().unwrap_or(0.0);
            let exact = 100e-9 + EDGE * limit / 5.0;
            let (times, values) = run(card, &switch, "z");
            let closed = values.iter().position(|&v| v < 1.0).unwrap();
            assert!(values[closed - 1] > 8.0);
            let [before, after] = [times[closed - 1], times[closed]];
            assert!(after - before < 1e-14, "{before} to {after}");
            assert!(
                (before - 1e-15..=after + 1e-15).contains(&exact),
                "{exact}: {before} to {after}"
            );
        }
    }
}

/// Return the collector voltage of an inverter with these sources at `in` and `g`.
fn inverter(card: &str, sources: &str) -> (Vec<f64>, Vec<f64>) {
    let deck = format!(
        "Vcc vcc 0 9\n{sources}RG g b 22k\nRB in b 1k\nRL vcc c 470\n\
         Q1 c1 b1 e1 QX\nRB1 b b1 1\nRC1 c c1 .3\nRE1 e1 0 .5\n\
         .model QX NPN({card})\n.tran 5n {STOP}\n"
    );
    trace(&deck, "c")
}

#[test]
fn very_short_steps_at_source_edges_do_not_stop_a_saturated_transistor() {
    // The second source starts its edge where the first one ends its fall. The two times
    // differ by the rounding of a sum, and by 1 ps in the other run. In the second case the
    // fall has no duration, and the run with 1 ps between the edges is the difficult one.
    for (edge, delays) in [("10n", ["380n", "380.001n"]), ("0", ["370.001n", "370n"])] {
        for card in CARDS {
            let [near, far] = delays.map(|delay| {
                inverter(
                    card,
                    &format!(
                        "Vin in 0 PULSE(0 5 120n {edge} {edge} 250n 1u)\n\
                         Vg g 0 PULSE(0 5 {delay} 10n 10n 200n 1u)\n"
                    ),
                )
            });
            let points = 1300;
            let mean = (0..=points)
                .map(|i| STOP * f64::from(i) / f64::from(points))
                .map(|time| (at(&near, time) - at(&far, time)).abs())
                .sum::<f64>()
                / f64::from(points);
            assert!(mean < 1e-3, "{edge} {card}: {mean} V");
        }
    }
}

/// Return the times and the currents of `Vg`, with 1 nF at `g`, for these sources and window.
fn gate_currents(card: &str, sources: &str, window: &str) -> Vec<(f64, f64)> {
    let deck = format!(
        "Vcc vcc 0 9\n{sources}CG g 0 1n\nRG g b 10k\nRB in b 1k\nRL vcc c 470\n\
         Q1 c1 b1 e1 QX\nRB1 b b1 1\nRC1 c c1 .3\nRE1 e1 0 .5\n\
         .model QX NPN({card})\n.tran 5n {window}\n"
    );
    let session = SimulationSession::from_netlist(&deck).unwrap();
    let request = AnalysisRequest::infer_from_specs(session.analyses());
    let mut samples = Vec::new();
    let flow = session
        .visit_transient(request, |sample| {
            samples.push((sample.time, sample.branch_currents["vg"]));
            Ok(Continue(()))
        })
        .unwrap();
    assert!(flow.is_continue());
    samples
}

/// The trapezoidal rule repeats an error of the first current with alternating signs.
fn assert_smooth(currents: &[(f64, f64)]) {
    assert!(currents.len() > 5, "{currents:?}");
    let turns = currents
        .windows(3)
        .map(|i| [i[1].1 - i[0].1, i[2].1 - i[1].1])
        .filter(|[a, b]| a * b < 0.0 && a.abs().min(b.abs()) > 5e-6)
        .count();
    assert!(turns < 3, "{currents:?}");
}

#[test]
fn a_capacitor_current_does_not_alternate_after_an_ideal_edge_that_joins_another() {
    let mut currents = gate_currents(
        CARDS[0],
        "Vin in 0 PULSE(0 5 120n 0 0 250n 1u)\nVg g 0 PULSE(0 5 370n 0 0 200n 1u)\n",
        "380n",
    );
    // The edge itself needs an impulse.
    currents.retain(|(time, _)| (370.00001e-9..371e-9).contains(time));
    assert_smooth(&currents);
}

#[test]
fn a_capacitor_current_does_not_alternate_if_the_window_starts_at_a_corner() {
    // 260 ns and the end of the fall at 140 + 10 + 100 + 10 ns differ by the rounding.
    let currents = gate_currents(
        CARDS[1],
        "Vin in 0 PULSE(0 5 40n 10n 10n 1u 5u)\nVg g 0 PULSE(0 5 140n 10n 10n 100n 5u)\n",
        "360n 260n",
    );
    assert_eq!(currents[0].0, 260e-9);
    assert_smooth(&currents[1..]);
}

#[test]
fn the_saved_window_can_start_and_end_beside_an_edge() {
    for edge in ["10n", "0"] {
        for delay in (100..400).step_by(20) {
            let source = format!("PULSE(0 5 {delay}n {edge} {edge} 70n 5u)");
            // The end of the pulse, whose exact time depends on the rounding of a sum.
            let end = delay + if edge == "0" { 70 } else { 90 };
            let sources = format!("Vin in 0 {source}\nVg g 0 0\n");
            let times = |window: &str| -> Vec<f64> {
                let samples = gate_currents(CARDS[1], &sources, window);
                samples.iter().map(|(time, _)| *time).collect()
            };
            let expected: f64 = format!("{end}e-9").parse().unwrap();
            for (window, sample) in [
                (format!("{end}n"), usize::MAX),
                (format!("{}n {end}n", end + 50), 0),
            ] {
                let times = times(&window);
                assert_eq!(times[sample.min(times.len() - 1)], expected, "{sources}");
                assert!(times.windows(2).all(|t| t[1] > t[0]), "{sources}");
            }
        }
    }
}

#[test]
fn a_pulse_without_a_solution_is_not_skipped() {
    // The closed switch pulls its own control voltage below the threshold, so the circuit has no
    // solution near the top of the pulse.
    let failed = "Convergence failed";
    let unsettled = "do not settle in a consistent state";
    for (model, peak, pulse, run, message) in [
        ("", 4.0, ".1n .1n .2n", "1u 20u", failed),
        ("", 4.0, "1p 1p 1p", "5n 1u", failed),
        ("VH=.5", 4.0, "1n 1n 0", "1u 20u", unsettled),
        ("VH=.5", 4.0, "200n 100n 100n", "5n 1u", unsettled),
        // Without a solution for only 0.04 ps.
        ("VH=.5", 2.503, ".1n .1n 0", "5n 1u", unsettled),
    ] {
        let deck = format!(
            "V1 r 0 PULSE(0 {peak} 500n {pulse} 1)\nR1 r a 1k\nS1 a 0 a 0 SM\nC1 r 0 1p\n\
             .model SM SW(VT=2 RON=1 ROFF=1meg {model})\n.tran {run}\n"
        );
        let mut session = SimulationSession::from_netlist(&deck).unwrap();
        let error = session.run(AnalysisRequest::Infer).err();
        let error = error.unwrap_or_else(|| panic!("no error for {pulse}"));
        assert!(error.to_string().contains(message), "{pulse}: {error}");
    }
}
