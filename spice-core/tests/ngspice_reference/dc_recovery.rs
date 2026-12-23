use super::{compare, ngspice, real_node_value, ACAnalysis, DCAnalysis, SimulationSession};

const FOLLOWER: &str = include_str!("../common/cmos_follower.cir");
const TL07X: &str = include_str!("../common/tl07x.cir");

fn compare_bias(label: &str, deck: &str, nodes: &[&str], abs: f64) {
    let session = SimulationSession::from_netlist(deck).unwrap();
    let voltages = DCAnalysis::new().run(session.circuit()).unwrap();
    for &node in nodes {
        // ngspice prints the hierarchy as x1.6, SPICECraft as X1.6.
        let [reference] = ngspice(deck, "op", [format!("v({})", node.to_lowercase())]);
        compare(
            &format!("{label} V({node})"),
            real_node_value(session.circuit(), &voltages, node).unwrap(),
            reference,
            abs,
            0.,
        );
    }
}

#[test]
#[ignore = "requires ngspice"]
fn two_stage_cmos_follower_across_its_input_range() {
    for i in 0..13 {
        let input = 0.5 + 0.25 * f64::from(i);
        let deck = FOLLOWER.replace("VP ip 0 2.5", &format!("VP ip 0 {input}"));
        compare_bias(
            &format!("follower at {input} V"),
            &deck,
            &["o", "y", "x", "t"],
            1e-7,
        );
    }
}

#[test]
#[ignore = "requires ngspice"]
fn clamped_operational_amplifier_macromodel() {
    for input in [-3., 0.5, 1.] {
        let deck = TL07X.replace("VI in 0 1", &format!("VI in 0 {input}"));
        compare_bias(
            &format!("TL07x follower at {input} V"),
            &deck,
            &["out", "X1.6", "X1.10"],
            1e-6,
        );
    }
}

#[test]
#[ignore = "requires ngspice"]
fn clamped_operational_amplifier_macromodel_over_frequency() {
    let deck = TL07X.replace("VI in 0 1", "VI in 0 1 AC 1");
    let probes: [String; 18] = std::array::from_fn(|i| {
        let part = ["real", "imag"][i % 2];
        format!("{part}(v(out)[{}])", i / 2)
    });
    let reference = ngspice(&deck, "ac dec 1 1 100meg", probes);
    let session = SimulationSession::from_netlist_strict(&deck, "tl07x.cir").unwrap();
    let out = session.circuit().get_node_index("out").unwrap() - 1;
    let points = ACAnalysis::new(1., 1e8, 9).run(session.circuit()).unwrap();
    assert_eq!(points.len(), 9);
    for (point, expected) in points.iter().zip(reference.chunks(2)) {
        let voltage = point.voltages[out];
        // The phase turns by more than half a turn, so scale by magnitude.
        let limit = 1e-6 * expected[0].hypot(expected[1]);
        for (part, actual, expected) in [
            ("real", voltage.re, expected[0]),
            ("imaginary", voltage.im, expected[1]),
        ] {
            let label = format!("TL07x follower at {} Hz, {part} V", point.frequency);
            compare(&label, actual, expected, limit, 0.);
        }
    }
}
