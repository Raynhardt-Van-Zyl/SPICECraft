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

#[test]
#[ignore = "requires ngspice"]
fn an_omitted_off_resistance_is_the_reciprocal_of_gmin() {
    for switch in [
        "S1 out 0 g 0 M\n.model M SW(VT=.5)",
        "W1 out 0 Vg M\n.model M CSW(IT=1m)",
    ] {
        let deck = format!("* Off switch\nVin in 0 1\nRin in out 10Meg\nVg g 0 0\n{switch}\n");
        let [expected] = ngspice(&deck, "op", ["v(out)"]);
        let session = SimulationSession::from_netlist_strict(&deck, "switch.cir").unwrap();
        let voltages = DCAnalysis::new().run(session.circuit()).unwrap();
        let actual = real_node_value(session.circuit(), &voltages, "out").unwrap();
        // The 1 pS node shunt takes another 10 µV across the feed.
        compare(
            "default off-resistance V",
            actual + 1e-5,
            expected,
            1e-9,
            0.,
        );
    }
}
