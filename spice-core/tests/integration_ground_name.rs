//! `GND` is node 0 in every netlist form. Each deck must give the same
//! result as the deck with a plain 0.
use spice_core::{
    circuit::{Circuit, NodeTable},
    engine::{real_node_value, AnalysisRequest, RunOutput, SimulationSession},
    netlist::{assemble_document_with_source_fallback, NetlistDocument},
    Result,
};

const FILE: &str = "gnd.cir";

fn both(deck: &str) -> [Result<SimulationSession>; 2] {
    [
        SimulationSession::from_netlist_strict(deck, FILE),
        SimulationSession::from_netlist(deck),
    ]
}

fn report(session: Result<SimulationSession>, deck: &str) -> String {
    let mut session = session.unwrap_or_else(|error| panic!("{error}\n{deck}"));
    let output = session
        .run(AnalysisRequest::Infer)
        .unwrap_or_else(|error| panic!("{error}\n{deck}"));
    // Branch currents have no fixed order.
    let text = format!("{output:?}").replace(['{', '}'], ", ");
    let mut parts: Vec<_> = text.split(", ").collect();
    parts.sort_unstable();
    format!("{:?} {}", session.node_names(), parts.join(", "))
}

fn voltage(session: &mut SimulationSession, node: &str) -> f64 {
    let RunOutput::OperatingPoint { voltages, .. } = session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected an operating point");
    };
    real_node_value(session.circuit(), &voltages, node).unwrap()
}

#[test]
fn a_divider_to_gnd_has_the_supply_across_it() {
    let deck =
        "* divider\nV1 vin GND DC 12\nR1 vin vout 10k\nR2 vout GND 10k\nR3 vout 0 1meg\n.op\n";
    for session in both(deck) {
        let mut session = session.unwrap();
        assert_eq!(session.node_names(), ["vin", "vout"]);
        // 12 V / (1 + 10k (1/10k + 1/1meg)).
        let actual = voltage(&mut session, "vout");
        assert!((actual - 12. / 2.01).abs() < 1e-6, "{actual}");
        for name in ["gnd", "GND", "Gnd", "0"] {
            assert_eq!(session.circuit().get_node_index(name), Some(0));
        }
    }
}

#[test]
fn every_card_and_probe_reads_gnd_as_node_0() {
    // A @ marks each place for the name of ground.
    let devices = "V1 a @ DC 1 AC 1\nR1 a b 1k\nC1 b @ 1n IC=0\nL1 b l 1m\nR2 l @ 1k\n\
        I1 @ b 1m\nE1 e @ b @ 2\nRE e @ 1k\nG1 @ g b @ 1m\nRG g @ 1k\nVs s @ 0\nRS b s 10k\n\
        F1 @ f Vs 2\nRF f @ 1k\nH1 h @ Vs 1k\nRH h @ 1k\nB1 k @ V={V(b)+V(b,@)+V(@)}\nRK k @ 1k\n\
        B2 k2 @ V=V(b)*V(@)+V(b)/(1+V(@))\nR9 k2 @ 1k\nL2 @ 0 1n\nL3 b b 1n\n\
        E2 p @ POLY(2) b @ @ e 0 1 1\nRP p @ 1k\nD1 b @ DX\nQ1 a b @ @ QX\nM1 a b @ @ MX\n\
        J1 a @ j JX\nRJ j @ 1k\nS1 a w b @ SX\nRW w @ 1k\nW1 a y Vs WX\nRY y @ 1k\n\
        X1 b @ cell\n.model DX D\n.model QX NPN\n.model MX NMOS(LEVEL=1 VTO=5)\n\
        .model JX NJF\n.model SX SW(VT=9)\n.model WX CSW(IT=9)\n\
        .subckt cell p n\nR1 p m 1k\nR2 m @ 1k\nR3 n m 1k\nB1 q @ V={V(m,@)*exp(V(@))}\nR4 q @ 1k\n.ends\n";
    let cases = [
        format!("{devices}.op\n"),
        format!("{devices}.dc V1 0 1 .5\n.meas dc top max V(b,@)\n"),
        format!("{devices}.ac dec 2 1k 100k\n"),
        format!("{devices}.ic V(b)=0 V(@)=0\n.tran 10n 100n\n"),
        format!("{devices}.tf V(b,@) V1\n"),
        format!("{devices}.sens V(b,@)\n"),
        "V1 a @ DC 1 AC 1\nR1 a b 1k\nD1 b @ DX\n.model DX D\n.noise V(b,@) V1 dec 2 1k 100k\n"
            .to_string(),
        "V1 a @ DC 0 DISTOF1 1m\nR1 a b 1k\nD1 b @ DX\n.model DX D\n\
         .disto lin 2 1k 2k\n.print disto V(b,@)\n"
            .to_string(),
        "I1 @ b 1m AC 1\nR1 b @ 1k\nC1 b @ 1n\n.pz b @ b @ vol pz\n".to_string(),
        // Older decks have a ground placeholder before a JFET model.
        "V1 a @ 1\nJ1 a @ j @ JX\nRJ j @ 1k\n.model JX NJF\n.op\n".to_string(),
        // The forward references reserve their nodes first.
        "F1 f @ V1 1\nRF f @ 1k\nV1 @ a 1\nR1 a @ 1k\n.op\n".to_string(),
    ];
    for case in cases {
        let deck = |ground: &str| format!("* t\n{}", case.replace('@', ground));
        let expected = both(&deck("0")).map(|session| report(session, &case));
        for ground in ["GND", "gnd", "Gnd"] {
            let deck = deck(ground);
            for (session, expected) in both(&deck).into_iter().zip(&expected) {
                // Only the label of a report repeats the authored name.
                let actual = report(session, &deck)
                    .replace(&format!(",{ground})"), ",0)")
                    .replace(&format!("\"{ground}\""), "\"0\"");
                assert_eq!(&actual, expected, "{deck}");
            }
        }
    }
}

#[test]
fn source_text_assembly_agrees() {
    // A diode without a model needs the assembly from source text.
    let deck = |ground: &str| {
        "* t\nV1 a @ 1\nR1 a b 1k\nR2 b @ 1k\nB1 k @ V={V(b,@)}\nRK k @ 1k\nD1 b @\nX1 cell p\n\
         .subckt cell p\nR1 p @ 1k\nV1 p @ 1\n.ends\n"
            .replace('@', ground)
    };
    let [expected, actual] = [deck("0"), deck("Gnd")].map(|deck| {
        let assembly = assemble_document_with_source_fallback(&NetlistDocument::new(&deck));
        let circuit = assembly.unwrap().circuit;
        let nodes: Vec<_> = circuit.elements().iter().map(|e| e.get_nodes()).collect();
        (circuit.node_count(), nodes)
    });
    assert_eq!(actual, expected);
}

#[test]
fn a_pin_named_gnd_is_a_pin() {
    let cell = ".subckt amp in out gnd\nR1 in out 1k\nR2 out GND 1k\n.ends\n\
                .subckt outer in out vss\nX1 in out vss amp\n.ends\n\
                .subckt shell in out gnd\nX1 in out gnd outer\n.ends\n\
                .subckt box in out vss\nX.a in out vss shell\n.ends\n";
    let top = "* t\nV1 in 0 2\nVlift lift 0 1\nRl lift 0 1k\n";
    let run = |call: &str| both(&format!("{top}{call}\n{cell}.op\n"));
    // Both readings agree when the pin is tied to ground.
    for call in [
        "X1 in out 0 amp",
        "X1 in out Gnd amp",
        "X1 in out 0 outer",
        "X1 in out gnd shell",
        "X1 in out 0 box",
    ] {
        for session in run(call) {
            let actual = voltage(&mut session.unwrap(), "out");
            assert!((actual - 1.).abs() < 1e-6, "{call}: {actual}");
        }
    }
    // The pin may have any case.
    for pin in ["GND", "Gnd"] {
        let deck = format!(
            "{top}X1 in out lift amp\n.subckt amp in out {pin}\nR1 in out 1k\nR2 out gnd 1k\n\
             .ends\n.op\n"
        );
        let [strict, _] = both(&deck);
        assert!(strict.err().unwrap().to_string().contains("'lift'"));
    }
    // Otherwise compatibility import keeps the net of the call.
    for (call, instance, line) in [
        ("X1 in out lift amp", "X1", 5),
        ("X1 (in out lift) amp", "X1", 5),
        ("X1 in out lift outer", "X1.X1", 11),
        // The bodies of these only contain calls.
        ("X1 in out lift shell", "X1", 5),
        ("X1 in out lift box", "X1.X.a", 17),
    ] {
        let [strict, compatible] = run(call);
        let actual = voltage(&mut compatible.unwrap(), "out");
        assert!((actual - 1.5).abs() < 1e-6, "{call}: {actual}");
        let error = strict.err().unwrap().to_string();
        assert!(
            error.contains(&format!("{FILE}:{line}"))
                && error.contains(&format!("'{instance}'"))
                && error.contains("'lift'"),
            "{error}"
        );
    }
}

#[test]
fn ground_as_an_output_and_a_nonzero_initial_value_stay_errors() {
    let deck = "* t\nV1 a 0 1\nR1 a 0 1k\n";
    for card in [".sens V(gnd)", ".sens V(GND,0)", ".op\n.ic V(gnd)=1"] {
        for session in both(&format!("{deck}{card}\n")) {
            let result = session.and_then(|mut session| session.run(AnalysisRequest::Infer));
            assert!(result.is_err(), "{card}");
        }
    }
}

#[test]
fn a_coil_between_two_names_of_ground_carries_no_current() {
    let deck = "* t\nL1 GND 0 1n\nV1 a 0 2\nR1 a b 1k\nR2 b 0 1k\n";
    for session in both(&format!("{deck}.op\n")) {
        let actual = voltage(&mut session.unwrap(), "b");
        assert!((actual - 1.).abs() < 1e-6, "{actual}");
    }
    for card in [".tran 1u 5u", ".tran 1u 5u UIC", ".ac dec 1 1 10"] {
        for session in both(&format!("{deck}{card}\n")) {
            session.unwrap().run(AnalysisRequest::Infer).unwrap();
        }
    }
}

#[test]
fn only_gnd_is_a_second_name() {
    for name in ["GND!", "gnd1", "ground", "00"] {
        let deck = format!("* t\nV1 a 0 1\nR1 a {name} 1k\nR2 {name} 0 1k\n.op\n");
        for session in both(&deck) {
            let actual = voltage(&mut session.unwrap(), name);
            assert!((actual - 0.5).abs() < 1e-6, "{name}: {actual}");
        }
    }
}

#[test]
fn circuits_built_in_rust_keep_exact_names() {
    let mut circuit = Circuit::new("programmatic");
    assert_ne!(circuit.get_or_create_node("GND"), 0);
    assert_ne!(NodeTable::new().create("gnd"), 0);
}
