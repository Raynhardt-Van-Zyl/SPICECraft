use super::{
    compare, measure_sweep, ngspice, real_node_value, ACAnalysis, AnalysisKind, DCAnalysis,
    SimulationSession,
};

const FOLLOWER: &str = include_str!("../common/cmos_follower.cir");
const TL07X: &str = include_str!("../common/tl07x.cir");
const POWER_MOSFET: &str = include_str!("../common/power_mosfet.cir");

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

#[test]
#[ignore = "requires ngspice"]
fn power_mosfet_macromodel_bias() {
    for gate in [0., 4., 5., 10.] {
        let deck = POWER_MOSFET.replace("VG in 0 0", &format!("VG in 0 {gate}"));
        compare_bias(
            &format!("power MOSFET at {gate} V"),
            &deck,
            &["d", "g", "X1.8", "X1.9", "X1.5", "X1.6"],
            1e-7,
        );
    }
}

#[test]
#[ignore = "requires ngspice"]
fn power_mosfet_macromodel_switching() {
    let pulse = "VG in 0 PULSE(0 10 1u 50n 50n 2u 10u)";
    let deck = POWER_MOSFET.replace("VG in 0 0", pulse) + ".TRAN 1n 6u 0 1n\n";
    // The gate drive starts to rise at 1 us and to fall at 3.05 us.
    let queries = [
        "WHEN V(d)=6 FALL=1",
        "WHEN V(d)=6 RISE=1",
        "FIND V(g) AT=1.2u",
        "FIND V(d) AT=2.5u",
    ];
    let actual = measure_sweep(&deck, AnalysisKind::Tran, queries);
    let commands: String = queries
        .iter()
        .enumerate()
        .map(|(i, query)| format!("\nmeas tran m{i} {query}"))
        .collect();
    let probes: [String; 4] = std::array::from_fn(|i| format!("m{i}"));
    // ngspice cannot follow the edges at the usual tolerances of this suite.
    let run = format!("option reltol=1e-6 abstol=1e-12 vntol=1e-9\nrun{commands}");
    let reference = ngspice(&deck, &run, probes);
    let limits = [1e-11, 1e-10, 1e-3, 1e-6];
    for i in 0..4 {
        compare(queries[i], actual[i], reference[i], limits[i], 0.);
    }
}
