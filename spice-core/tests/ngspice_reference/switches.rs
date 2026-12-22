use super::{compare, ngspice};
use spice_core::{
    analysis::DCAnalysis,
    engine::{real_node_value, AnalysisRequest, RunOutput, SimulationSession},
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
fn hysteretic_switches_follow_a_control_sweep_in_both_directions() {
    let loops = [
        (
            "Vc",
            "",
            "Vc c 0 0\nS1 out 0 c 0 M\n.model M SW(RON=1k ROFF=1Meg VT=1 VH=.5)",
        ),
        (
            "Ic",
            "m",
            "Ic 0 c 0\nVm c 0 0\nW1 out 0 Vm M\n.model M CSW(RON=1k ROFF=1Meg IT=1m IH=.5m)",
        ),
    ];
    for (source, unit, switch) in loops {
        for (start, stop, step) in [("0", "2", ".25"), ("2", "0", "-.25")] {
            let deck = format!("* Hold band\nVs in 0 1\nRs in out 1k\n{switch}\n");
            let sweep = format!("dc {source} {start}{unit} {stop}{unit} {step}{unit}");
            let probes: [String; 9] = std::array::from_fn(|i| format!("v(out)[{i}]"));
            let expected = ngspice(&deck, &sweep, probes);
            let deck = format!("{deck}.{sweep}\n");
            let mut session = SimulationSession::from_netlist_strict(&deck, "band.cir").unwrap();
            let RunOutput::DcSweep { result, .. } = session.run(AnalysisRequest::Infer).unwrap()
            else {
                panic!("expected a DC sweep")
            };
            assert_eq!(result.node_voltages.len(), 9);
            for (i, (row, reference)) in result.node_voltages.iter().zip(expected).enumerate() {
                let actual = real_node_value(session.circuit(), row, "out").unwrap();
                compare(&format!("{sweep} [{i}] V"), actual, reference, 1e-8, 0.);
            }
        }
    }
}

#[test]
#[ignore = "requires ngspice"]
fn an_initially_on_switch_holds_inside_its_band() {
    for control in ["0.2", "0.8", "1", "1.2", "1.8"] {
        let deck = format!(
            "* Initial state\nVs in 0 1\nRs in out 1k\nVc c 0 {control}\nS1 out 0 c 0 M ON\n\
             .model M SW(RON=1k ROFF=1Meg VT=1 VH=.5)\n"
        );
        let [expected] = ngspice(&deck, "op", ["v(out)"]);
        let session = SimulationSession::from_netlist_strict(&deck, "initial.cir").unwrap();
        let voltages = DCAnalysis::new().run(session.circuit()).unwrap();
        let actual = real_node_value(session.circuit(), &voltages, "out").unwrap();
        compare(&format!("ON at {control} V"), actual, expected, 1e-8, 0.);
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
