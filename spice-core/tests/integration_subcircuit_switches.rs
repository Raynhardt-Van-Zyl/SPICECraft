//! S and W switches inside subcircuit definitions.
use spice_core::{
    analysis::{ACAnalysis, DCAnalysis, DCSweepAnalysis, TransientAnalysis},
    circuit::Circuit,
    engine::SimulationSession,
    parser::parse_netlist,
};

const CELL: &str = "\
.subckt cell in out ctl
R1 in out 1k
S1 out s ctl 0 Local ON
W1 out 0 VSENSE Meter
Rb ctl b 1k
Vsense b 0 0
Rs s 0 500
C1 out 0 1n
.model Local SW(RON=500 ROFF=1G VT=1 VH=.5)
.ends
";
const DRIVE: &str = "Vin top 0 DC 2 AC 1\nVa ca 0 PULSE(0 2 1u .5u .5u 2u 5u)\n\
                     Vb cb 0 PULSE(1.2 -1 1u .5u .5u 2u 5u)\n\
                     .model Meter CSW(RON=100 ROFF=1G IT=1.7m IH=.1m)\n";

fn session(deck: &str) -> SimulationSession {
    SimulationSession::from_netlist_strict(deck, "cells.cir").unwrap()
}

fn node(circuit: &Circuit, name: &str) -> usize {
    circuit.get_node_index(name).unwrap() - 1
}

fn refusal(deck: &str) -> String {
    match SimulationSession::from_netlist_strict(deck, "cells.cir") {
        Ok(_) => panic!("accepted {deck}"),
        Err(error) => error.to_string(),
    }
}

/// The same circuit written with and without the two calls.
fn pair() -> [SimulationSession; 2] {
    let nested = format!(
        "{DRIVE}X1 top oa ca cell\nXup top ob cb Wrap\n\
                          .subckt wrap p q c\nX2 p q c CELL\n.ends\n{CELL}"
    );
    let mut flat = DRIVE.to_string();
    for (path, out, ctl) in [("X1", "oa", "ca"), ("Xup.X2", "ob", "cb")] {
        let id = path.replace('.', "_");
        flat += &format!(
            "R1{id} top {out} 1k\nS1{id} {out} {path}.s {ctl} 0 Local ON\n\
             W1{id} {out} 0 Vsense{id} Meter\nRb{id} {ctl} {path}.b 1k\nVsense{id} {path}.b 0 0\n\
             Rs{id} {path}.s 0 500\nC1{id} {out} 0 1n\n"
        );
    }
    flat += ".model Local SW(RON=500 ROFF=1G VT=1 VH=.5)\n";
    [session(&nested), session(&flat)]
}

#[test]
fn nested_switches_match_the_flat_circuit_in_every_analysis() {
    let [mut nested, mut flat] = pair();
    let names = [
        "top", "oa", "ob", "ca", "cb", "X1.s", "X1.b", "Xup.X2.s", "Xup.X2.b",
    ];
    let row = |circuit: &Circuit, voltages: &nalgebra::DVector<f64>| {
        names.map(|name| voltages[node(circuit, name)].to_bits())
    };
    let bias =
        |s: &SimulationSession| row(s.circuit(), &DCAnalysis::new().run(s.circuit()).unwrap());
    assert_eq!(bias(&nested), bias(&flat));

    let sweep = |s: &mut SimulationSession| {
        let result = DCSweepAnalysis::new()
            .sweep_1d(s.circuit_mut(), "Va", 2., -1., 31)
            .unwrap();
        result
            .node_voltages
            .iter()
            .map(|v| row(s.circuit(), v))
            .collect::<Vec<_>>()
    };
    assert_eq!(sweep(&mut nested), sweep(&mut flat));

    let transient = |s: &SimulationSession| {
        let trace = TransientAnalysis::new(12e-6, 0.1e-6)
            .run(s.circuit())
            .unwrap();
        let rows = trace
            .voltages
            .iter()
            .map(|v| row(s.circuit(), v))
            .collect::<Vec<_>>();
        (trace.time_points, rows)
    };
    assert_eq!(transient(&nested), transient(&flat));

    let ac = |s: &SimulationSession| {
        let point = ACAnalysis::new(1e5, 1e5, 1)
            .run(s.circuit())
            .unwrap()
            .remove(0);
        names.map(|name| point.voltages[node(s.circuit(), name)])
    };
    assert_eq!(ac(&nested), ac(&flat));
}

#[test]
fn each_instance_keeps_its_own_state() {
    // Both controls end inside the band, from opposite sides.
    let deck = format!(
        "Vin top 0 2\nVa ca 0 PWL(0 0 1u 1)\nVb cb 0 PWL(0 1.6 1u 1)\n\
                        X1 top oa ca cell\nX2 top ob cb cell\n{CELL}\
                        .model Meter CSW(RON=100 ROFF=1G IT=1)\n"
    );
    let session = session(&deck);
    let trace = TransientAnalysis::new(40e-6, 1e-7)
        .run(session.circuit())
        .unwrap();
    let last = trace.voltages.last().unwrap();
    assert!((last[node(session.circuit(), "oa")] - 2.).abs() < 1e-5);
    assert!((last[node(session.circuit(), "ob")] - 1.).abs() < 1e-5);
}

#[test]
fn local_models_hide_global_ones_in_each_definition() {
    // The three divider ratios follow RON of the model each scope sees.
    let deck = "Vin in 0 4\nVc c 0 1\nR0 in a 1k\nS0 a 0 c 0 M\n\
                X1 in b c own\nX2 in d c shared\n\
                .subckt own in out c\nR1 in out 1k\nS1 out 0 c 0 M\n.model M SW(RON=3k)\n.ends\n\
                .subckt shared in out c\nR1 in out 1k\nS1 out 0 c 0 M\n.ends\n\
                .model M SW(RON=1k)\n";
    let session = session(deck);
    let voltages = DCAnalysis::new().run(session.circuit()).unwrap();
    for (name, expected) in [("a", 2.), ("b", 3.), ("d", 2.)] {
        assert!(
            (voltages[node(session.circuit(), name)] - expected).abs() < 1e-7,
            "{name}"
        );
    }
}

#[test]
fn a_current_control_reads_only_a_local_voltage_branch() {
    // The outer Vm carries no current, the inner one 1 mA. E, H and B
    // voltage branches can also control the switch.
    for sense in ["Vm m 0 0", "Em m 0 0 0 1", "Bm m 0 V=0"] {
        let name = sense.split(' ').next().unwrap();
        let deck = format!(
            "Vin in 0 2\nVm x 0 0\nRx x 0 1k\nX1 in out sw\n.subckt sw in out\n\
             R1 in out 1k\nW1 out 0 {} M\nR2 in m 2k\n{sense}\n\
             .model M CSW(RON=1k ROFF=1G IT=.5m)\n.ends\n",
            name.to_uppercase()
        );
        let circuit = parse_netlist(&deck).unwrap();
        let voltages = DCAnalysis::new().run(&circuit).unwrap();
        assert!(
            (voltages[node(&circuit, "out")] - 1.).abs() < 1e-7,
            "{sense}"
        );
    }
    let deck = |sense: &str, local: &str| {
        format!(
            "Vin in 0 2\nVm in x 0\nRx x 0 1k\nX1 in out sw\n.subckt sw in out\n\
             R1 in out 1k\nW1 out 0 {sense} M\n{local}.model M CSW(RON=1k)\n.ends\n"
        )
    };
    for deck in [deck("Vm", ""), deck("R1", ""), deck("Im", "Im out 0 1m\n")] {
        let error = refusal(&deck);
        assert!(
            error.contains("X1.W1") && error.contains("local independent"),
            "{error}"
        );
    }
}

#[test]
fn malformed_nested_switches_are_refused() {
    let deck = |card: &str| {
        format!(
            "Vin in 0 2\nX1 in cell\n.subckt cell p\nVm p q 0\nRq q 0 1k\n{card}\n\
             .model Ms SW(RON=1)\n.model Mc CSW(RON=1)\n.ends\n"
        )
    };
    for (card, part) in [
        ("S1 p 0 q 0 Mc", "cannot use model 'Mc'"),
        ("W1 p 0 Vm Ms", "cannot use model 'Ms'"),
        ("S1 p 0 q 0 None", "undefined model 'None'"),
        ("S1 p 0 q 0 Ms IC=1", "unsupported option 'IC=1'"),
        ("S1 p 0 q 0", "requires a declared model"),
        ("W1 p 0 Vm", "requires a declared model"),
        ("T1 p 0 q 0 Z0=50 TD=1n", "X1.T1"),
    ] {
        let error = refusal(&deck(card));
        assert!(error.contains(part), "{card}: {error}");
    }
    // Compatibility input reports short cards with the instance path.
    for card in ["S1 p 0 Ms", "W1 p 0 Mc"] {
        let error = parse_netlist(&deck(card)).err().unwrap().to_string();
        assert!(error.contains("X1.") && error.contains("fields"), "{error}");
    }
}

#[test]
fn a_nested_current_switch_honors_its_initial_state() {
    // The control current of 1 mA stays inside the hold band.
    for (flag, expected) in [("", 2.), ("OFF", 2.), ("ON", 1.)] {
        let deck = format!(
            "Vin in 0 2\nX1 in out sw\n.subckt sw in out\nR1 in out 1k\nW1 out 0 Vs M {flag}\n\
             R2 in m 2k\nVs m 0 0\n.model M CSW(RON=1k ROFF=1T IT=1m IH=.5m)\n.ends\n"
        );
        let circuit = parse_netlist(&deck).unwrap();
        let voltages = DCAnalysis::new().run(&circuit).unwrap();
        let out = voltages[node(&circuit, "out")];
        assert!((out - expected).abs() < 1e-7, "{flag}: {out}");
    }
}
