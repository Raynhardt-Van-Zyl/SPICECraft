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
