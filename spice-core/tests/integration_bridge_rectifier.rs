//! A rectifier bridge that blocks leaves its winding on leakage alone. There,
//! the rounding of the large terms moves the winding by more than the Newton
//! tolerance. A step must accept that instead of failing.
use spice_core::analysis::{TransientAnalysis, TransientStartup};
use spice_core::parser::parse_netlist;
use std::ops::ControlFlow;

/// Run a bridge from just before a crest of the mains until it has blocked for
/// a while. Return the time and the voltages of the output and of both inputs.
fn bridge(parts: [&str; 4], bleeder: &str) -> Vec<[f64; 4]> {
    let [amplitude, winding, model, capacitor] = parts;
    let deck = format!(
        ".title Bridge rectifier\n\
         V1 a b SIN(0 {amplitude} 50 0 0 80)\n\
         Rs a a1 {winding}\n\
         D1 a1 p DR\n\
         D2 b p DR\n\
         D3 0 a1 DR\n\
         D4 0 b DR\n\
         C1 p 0 {capacitor}\n\
         Rl p 0 100\n\
         {bleeder}\n\
         .model DR D({model})\n"
    );
    let circuit = parse_netlist(&deck).unwrap();
    let [p, a, b] = ["p", "a1", "b"].map(|name| circuit.get_node_index(name).unwrap() - 1);
    let result = TransientAnalysis::new(3e-3, 20e-6)
        .run(&circuit)
        .unwrap_or_else(|error| panic!("{parts:?} {bleeder}: {error}"));
    let rows = result.time_points.iter().zip(&result.voltages);
    rows.map(|(&t, x)| [t, x[p], x[a], x[b]]).collect()
}

fn output_at(rows: &[[f64; 4]], time: f64) -> f64 {
    let next = rows.iter().position(|row| row[0] >= time).unwrap();
    let ([t0, v0, ..], [t1, v1, ..]) = (rows[next - 1], rows[next]);
    v0 + (v1 - v0) * (time - t0) / (t1 - t0)
}

#[test]
fn a_blocking_bridge_with_a_floating_winding_completes() {
    for parts in [
        ["17", "0.5", "IS=1n N=1.8 RS=40m", "470u"],
        ["17", "0.5", "IS=1n N=1.8", "470u"],
        ["17", "5", "IS=1n N=1", "47u"],
        ["5", "1m", "IS=1e-14 N=1", "4700u"],
        ["325", "5", "IS=1n N=1.8 RS=40m", "47u"],
        ["325", "0.5", "IS=1e-14 N=1 RS=40m", "47u"],
    ] {
        let floating = bridge(parts, "");
        // A resistor from the winding to ground fixes its voltage and takes
        // only microamperes from the output.
        let held = bridge(parts, "Rb b 0 10meg");
        let peak: f64 = parts[0].parse().unwrap();
        for time in [0.5e-3, 1e-3, 1.5e-3, 2e-3, 2.9e-3] {
            let [free, fixed] = [&floating, &held].map(|rows| output_at(rows, time));
            assert!(
                (free - fixed).abs() < 1e-4 * peak,
                "{parts:?} {time}: {free} {fixed}"
            );
        }
        // Past the crest no diode has more than a few amperes, so the winding
        // stays between one diode drop below ground and one above the output.
        for [time, output, ends @ ..] in floating.into_iter().filter(|row| row[0] > 1e-3) {
            for pin in ends {
                assert!(
                    (-2.0..output + 2.0).contains(&pin),
                    "{parts:?} {time}: {pin} {output}"
                );
            }
        }
    }
}

#[test]
fn a_switch_can_change_while_the_bridge_blocks() {
    let circuit = parse_netlist(
        "V1 a b SIN(0 5 50 0 0 80)\nRs a a1 1m\nD1 a1 p DR\nD2 b p DR\nD3 0 a1 DR\n\
         D4 0 b DR\nC1 p 0 47u\nRl p 0 100\nVc c 0 PULSE(0 1 1.5m 10u 10u 40u 100u)\n\
         V2 v 0 5\nR2 v q 1k\nS1 q 0 c 0 SH\n\
         .model DR D(IS=1e-14 N=1)\n.model SH SW(VT=.5 VH=.1 RON=1k)\n",
    )
    .unwrap();
    let result = TransientAnalysis::new(3e-3, 20e-6).run(&circuit).unwrap();
    let q = circuit.get_node_index("q").unwrap() - 1;
    let samples = result.time_points.iter().zip(&result.voltages);
    for (&time, x) in samples.skip(1) {
        // The control passes 0.6 V upwards and 0.4 V downwards.
        let phase = (time - 1.5e-3).rem_euclid(100e-6);
        let is_closed = time > 1.5e-3 && (6e-6..56e-6).contains(&phase);
        if (phase - 6e-6).abs().min((phase - 56e-6).abs()) > 1e-6 {
            let expected = if is_closed { 2.5 } else { 5.0 };
            assert!((x[q] - expected).abs() < 1e-3, "{time}: {}", x[q]);
        }
    }
}

#[test]
fn a_high_voltage_beside_a_circuit_does_not_loosen_its_steps() {
    // Q2 takes its current through 1 kilohm from 12 V, so no trial that solves
    // the circuit has its collector above 12 V.
    for rail in ["3k", "6.6k", "11k"] {
        let circuit = parse_netlist(&format!(
            "VH h 0 {rail}\nRH h 0 10meg\nV1 in 0 SIN(2.5 2 1k)\nVCC vcc 0 12\nRB in b1 1k\n\
             RC1 vcc c1 2.2k\nRC2 vcc out 1k\nRE e 0 220\nRX c1 b2 10k\nRY b2 0 22k\n\
             Q1 c1 b1 e Q\nQ2 out b2 e Q\n.model Q NPN(IS=1e-14 BF=100 VAF=100)\n"
        ))
        .unwrap();
        let out = circuit.get_node_index("out").unwrap() - 1;
        let mut highest = 0.0_f64;
        // The trigger may stop the run when it flips. Only the samples count.
        let _ = TransientAnalysis::new(2e-3, 5e-6).visit_window(
            &circuit,
            0.0,
            None,
            TransientStartup::OperatingPoint,
            |sample| {
                highest = highest.max(sample.voltages[out]);
                Ok(ControlFlow::Continue(()))
            },
        );
        assert!((highest - 12.0).abs() < 1e-3, "{rail}: {highest}");
    }
}

#[test]
fn rounding_of_a_floating_part_does_not_hide_an_unsolved_diode() {
    // A source without any path to ground drives a diode through 1 megohm.
    for series in ["1m", "10m", "1"] {
        let circuit = parse_netlist(&format!(
            "V1 a b SIN(24 2 1k)\nRs a x {series}\nR1 x c 1meg\nD1 c b D\n\
             .model D D(IS=1e-18)\n"
        ))
        .unwrap();
        let [c, b] = ["c", "b"].map(|name| circuit.get_node_index(name).unwrap() - 1);
        let result = TransientAnalysis::new(1e-3, 5e-6).run(&circuit).unwrap();
        for (time, x) in result.time_points.iter().zip(&result.voltages).skip(1) {
            let source = 24.0 + 2.0 * (std::f64::consts::TAU * 1e3 * time).sin();
            // The diode law at 27 degrees, k T / q = 25.8649 mV.
            let mut exact = 0.8;
            for _ in 0..20 {
                exact = 0.025_864_9 * ((source - exact) / 1e6 / 1e-18).ln();
            }
            let actual = x[c] - x[b];
            assert!(
                (actual - exact).abs() < 1e-5,
                "{series} {time}: {actual} {exact}"
            );
        }
    }
}

#[test]
fn a_step_without_a_current_path_still_fails() {
    // The switch opens at 1 us. Then only the shunt of 1 pS at each node could
    // carry the current of I1, at -300 MV.
    let circuit = parse_netlist(
        "V1 in 0 5\nS1 in a g 0 M\nR2 a c 1k\nD1 c e D\nI1 e 0 1m\n\
         Vg g 0 PULSE(5 0 1u 1n 1n 1 2)\n.model D D(IS=1e-15)\n\
         .model M SW(RON=1 ROFF=1e15 VT=2.5)\n",
    )
    .unwrap();
    let error = TransientAnalysis::new(5e-6, 1e-6)
        .run(&circuit)
        .unwrap_err()
        .to_string();
    assert!(error.contains("transient solve failed"), "{error}");
}
