use super::{compare, ngspice};
use spice_core::{
    analysis::DCAnalysis,
    engine::{real_node_value, SimulationSession},
};

#[test]
#[ignore = "requires ngspice"]
fn current_switch_follows_the_signed_sense_current() {
    // The F source reads the same branch, so both controls must agree.
    for (drive, sense) in [(1, "0"), (-1, "0"), (1, "vc"), (-1, "vc")] {
        let (meter, name) = match sense {
            "vc" => ("RC ctl 0 1k", "VC"),
            _ => ("RC ctl s 1k\nVs s 0 0", "Vs"),
        };
        let deck = format!(
            "* Current switch\nVin in 0 5\nVC ctl 0 {drive}\n{meter}\nW1 in out {name} M\n\
             RL out 0 1k\nF1 0 f {name} 1\nRF f 0 1k\n.model M CSW(RON=1 ROFF=1Meg IT=0.5m)\n"
        );
        let expected = ngspice(&deck, "op", ["v(out)", "v(f)"]);
        let session = SimulationSession::from_netlist_strict(&deck, "switch.cir").unwrap();
        let voltages = DCAnalysis::new().run(session.circuit()).unwrap();
        for (node, reference) in ["out", "f"].into_iter().zip(expected) {
            compare(
                &format!("W sensing {name} at {drive} V, {node} V"),
                real_node_value(session.circuit(), &voltages, node).unwrap(),
                reference,
                2e-8,
                1e-8,
            );
        }
    }
}
