//! Very short steps with a saturated transistor whose stored charge sits behind small resistors.
//!
//! The solver takes steps down to 1e-22 s where a threshold switch changes or edges of two
//! sources meet. The charge gives currents there whose rounding moves the voltages by more than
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
    // differ by the rounding of a sum, and by 1 ps in the other run. The second case has edges
    // without a duration.
    for (edge, delays) in [("10n", ["380n", "380.001n"]), ("0", ["0", "1p"])] {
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

#[test]
fn a_capacitor_current_does_not_alternate_after_an_ideal_edge_that_joins_another() {
    let deck = format!(
        "Vcc vcc 0 9\nVin in 0 PULSE(0 5 120n 0 0 250n 1u)\nVg g 0 PULSE(0 5 370n 0 0 200n 1u)\n\
         CG g 0 1n\nRG g b 10k\nRB in b 1k\nRL vcc c 470\nQ1 c1 b1 e1 QX\nRB1 b b1 1\n\
         RC1 c c1 .3\nRE1 e1 0 .5\n.model QX NPN({})\n.tran 5n 380n\n",
        CARDS[0]
    );
    let session = SimulationSession::from_netlist(&deck).unwrap();
    let request = AnalysisRequest::infer_from_specs(session.analyses());
    let mut currents = Vec::new();
    let flow = session
        .visit_transient(request, |sample| {
            // The edge itself needs an impulse.
            if (370.00001e-9..371e-9).contains(&sample.time) {
                currents.push(sample.branch_currents["vg"]);
            }
            Ok(Continue(()))
        })
        .unwrap();
    assert!(flow.is_continue());
    assert!(currents.len() > 5, "{currents:?}");
    let turns = currents
        .windows(3)
        .map(|i| [i[1] - i[0], i[2] - i[1]])
        .filter(|[a, b]| a * b < 0.0 && a.abs().min(b.abs()) > 5e-6)
        .count();
    assert!(turns < 3, "{currents:?}");
}
