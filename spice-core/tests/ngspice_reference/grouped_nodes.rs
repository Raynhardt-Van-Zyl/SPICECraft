use super::{compare, ngspice, real_node_value, SimulationSession};
use spice_core::analysis::DCAnalysis;

#[test]
#[ignore = "requires ngspice"]
fn grouped_nodes_connect_as_in_ngspice() {
    // ngspice does not find the model after a group on a D or M card, so
    // these use commas only.
    let deck = "* Grouped nodes\nV1 (a 0) 5\nR1 (a,b) 1k\nR2 ( b , 0 )2k\nR3 (a) (c) 3k\n\
                L1 c, d, 1m\nR4 (net(1) d) 1k\nR5 (net(1),0) 2k\n\
                E1 (e 0) (b,0) .5\nRe (e 0) 1k\nG1 (0 g) (c 0) 1m\nRg g,0 1k\n\
                I1 (0 i) 1m\nD1 i, 0 DX\nM1 m, a, 0, 0 MX W=10u L=1u\nRm (a m) 1k\n\
                J1 (a 0 j) JX\nRj (j 0) 1k\nS1 (a s) (a 0) SX\nRs (s 0) 1k\n\
                X1 (a,x) cell k=3k\nRx (x 0) 1k\n.subckt cell (p, n) k=1k\nRc (p n) {k}\n.ends\n\
                .model DX D(IS=1f)\n.model MX NMOS(VTO=1 KP=100u)\n.model JX NJF(VTO=-2 BETA=1m)\n\
                .model SX SW(VT=1 RON=1k ROFF=1meg)\n";
    let names = ["b", "c", "d", "e", "g", "i", "m", "j", "s", "x"];
    let expected = ngspice(deck, "op", names.map(|name| format!("v({name})")));
    for session in [
        SimulationSession::from_netlist_strict(&format!("{deck}.op\n"), "groups.cir"),
        SimulationSession::from_netlist(deck),
    ] {
        let session = session.unwrap();
        let voltages = DCAnalysis::new().run(session.circuit()).unwrap();
        for (name, reference) in names.into_iter().zip(expected) {
            let actual = real_node_value(session.circuit(), &voltages, name).unwrap();
            compare(&format!("Grouped {name} V"), actual, reference, 2e-6, 0.);
        }
    }
}
