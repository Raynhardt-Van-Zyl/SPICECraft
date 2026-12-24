//! A rectifier bridge that blocks leaves its winding on leakage alone. There,
//! the rounding of the large terms moves the winding by more than the Newton
//! tolerance. A step must accept that instead of failing.
use spice_core::analysis::TransientAnalysis;
use spice_core::parser::parse_netlist;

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
