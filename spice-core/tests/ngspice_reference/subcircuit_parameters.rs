use super::{compare, ngspice, real_node_value, ACAnalysis, DCAnalysis, SimulationSession};

/// Two amplifier stages of one definition. Each has its own transistor
/// model, a nested bias cell and a global name that a local one hides.
const DECK: &str = "* Parameterized stages\n.param rl=4.7k beta=80\nVcc vcc 0 9\nVin in 0 DC 0 AC 1\n\
    X1 in m vcc stage PARAMS: beta={2*beta} rl={rl/2}\nX2 m out vcc stage is = 5f\nRo out 0 22k\n\
    .subckt stage p q s PARAMS: rl=3.3k beta=120 is={10*1e-15/10}\n\
    .param re={rl/10} fc=2k\nCin p b {1/(6.2831853*fc*10k)}\nXb b s bias top=47k\n\
    Q1 q b e QS\nRc s q {rl}\nRe e 0 {re}\n.model QS NPN(IS={is} BF={beta} VAF={rl/50} CJC=4p)\n.ends\n\
    .subckt bias b s top=10k bottom={top/4.7}\nR1 s b {top}\nR2 b 0 {bottom}\nR3 b 0 {100*rl}\n.ends\n";

#[test]
#[ignore = "requires ngspice"]
fn parameterized_amplifier_stages() {
    let session = SimulationSession::from_netlist_strict(DECK, "stages.cir").unwrap();
    let nodes = ["m", "out", "x1.b", "x1.e", "x2.b", "x2.e"];
    let probes: [String; 6] = std::array::from_fn(|i| format!("v({})", nodes[i]));
    let mut dc = DCAnalysis::new();
    dc.newton.reltol = 1e-9;
    dc.newton.vntol = 1e-10;
    let bias = dc.run(session.circuit()).unwrap();
    for (node, expected) in nodes.into_iter().zip(ngspice(DECK, "op", probes)) {
        let actual = real_node_value(session.circuit(), &bias, node).unwrap();
        compare(&format!("stages {node} V"), actual, expected, 5e-6, 0.);
    }

    let probes: [String; 8] = std::array::from_fn(|i| {
        let part = ["real", "imag"][i % 2];
        format!("{part}(v(out)[{}])", i / 2)
    });
    let reference = ngspice(DECK, "ac dec 1 100 100k", probes);
    let out = session.circuit().get_node_index("out").unwrap() - 1;
    let points = ACAnalysis::new(100., 1e5, 4)
        .run(session.circuit())
        .unwrap();
    assert_eq!(points.len(), 4);
    for (point, expected) in points.iter().zip(reference.chunks(2)) {
        let voltage = point.voltages[out];
        let limit = 1e-5 * expected[0].hypot(expected[1]);
        for (part, actual, expected) in [
            ("real", voltage.re, expected[0]),
            ("imaginary", voltage.im, expected[1]),
        ] {
            let label = format!("stages at {} Hz, {part} V", point.frequency);
            compare(&label, actual, expected, limit, 0.);
        }
    }
}
