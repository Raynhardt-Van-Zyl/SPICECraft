use super::{compare, ngspice, real_node_value, AnalysisRequest, RunOutput, SimulationSession};

#[test]
#[ignore = "requires ngspice"]
fn linear_polynomials_of_all_four_controlled_sources() {
    let deck = "* Linear POLY sources\nVA a 0 0\nVB b 0 3\nX1 a b e f g h cell\n\
                .subckt cell p q e f g h\nRp p s 1k\nVs s 0 0\nRq q t 2k\nVt t 0 0\n\
                E1 e 0 POLY(2) p q q 0 1 10 -4\nRe e 0 1k\n\
                F1 0 f POLY(2) Vs Vt 1m 2 3\nRf f 0 1k\n\
                G1 0 g POLY(3) (p,0) (q,0) (f,g) 1m 2m -1m .5m\nRg g 0 1k\n\
                H1 h 0 POLY(2) Vt Vs .25 1k -3k 0 0\nRh h 0 1k\n.ends\n";
    let sweep = "dc VA -2 2 1";
    let names = ["e", "f", "g", "h"];
    let probes: [String; 20] = std::array::from_fn(|i| format!("v({})[{}]", names[i / 5], i % 5));
    let expected = ngspice(deck, sweep, probes);
    let input = format!("{deck}.{sweep}\n");
    let mut session = SimulationSession::from_netlist_strict(&input, "poly.cir").unwrap();
    let RunOutput::DcSweep { result, .. } = session.run(AnalysisRequest::Infer).unwrap() else {
        panic!("expected a DC sweep")
    };
    assert_eq!(result.node_voltages.len(), 5);
    for (i, reference) in expected.into_iter().enumerate() {
        let (name, point) = (names[i / 5], i % 5);
        let row = &result.node_voltages[point];
        let actual = real_node_value(session.circuit(), row, name).unwrap();
        compare(
            &format!("POLY {name}[{point}] V"),
            actual,
            reference,
            5e-8,
            0.,
        );
    }
}
