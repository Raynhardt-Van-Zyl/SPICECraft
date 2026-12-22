use super::{compare, ngspice, real_node_value, DCAnalysis, SimulationSession};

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
