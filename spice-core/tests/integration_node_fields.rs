//! Node fields with parentheses or commas, as in `R1 (a, o) 1k`.
use spice_core::{
    analysis::DCAnalysis,
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    netlist::{assemble_document, assemble_document_with_source_fallback},
    parser::parse_netlist_document,
};

const MODELS: &str = ".model DX D\n.model QX NPN\n.model MX NMOS\n.model JX NJF\n\
                      .model SX SW(RON=1 ROFF=1MEG VT=1)\n.model WX CSW(RON=1 ROFF=1MEG IT=1m)\n";

fn check(deck: &str, node: &str, owner: &str, line: usize) {
    let message = if node == owner {
        format!("invalid name '{owner}'")
    } else {
        format!("invalid field '{node}' on '{owner}'")
    };
    let strict = SimulationSession::from_netlist_strict(deck, "nodes.cir")
        .err()
        .unwrap_or_else(|| panic!("strict import accepted\n{deck}"))
        .to_string();
    assert!(strict.contains(&message), "{message}\n{strict}\n{deck}");
    assert!(
        strict.contains(&format!("nodes.cir:{line}: ")),
        "line {line}: {strict}\n{deck}"
    );
    let permissive = SimulationSession::from_netlist(deck)
        .err()
        .unwrap_or_else(|| panic!("permissive import accepted\n{deck}"))
        .to_string();
    assert!(permissive.contains(&message), "{message}\n{permissive}");
}

const CARDS: [&str; 30] = [
    "R1 @ 1k",
    "R1 @ RX 1k",
    "C1 @ 1n",
    "L1 @ 1u",
    "V1 @ 1",
    "I1 @ 1m",
    "D1 @ DX",
    "B1 @ V=2",
    "B1 @ I=V(s, 0) + 3",
    "F1 @ VS 2",
    "H1 @ VS 2",
    "W1 @ VS WX",
    "E1 @ s 0 2",
    "E1 o 0 @ 2",
    "E1 @ POLY(1) (s,0) 0 2",
    "F1 @ POLY(1) VS 0 2",
    "G1 @ s 0 2",
    "G1 o 0 @ 2",
    "S1 @ s 0 SX",
    "S1 o 0 @ SX OFF",
    "Q1 s @ QX",
    "Q1 s @ 0 QX",
    "Q1 s 0 @ QX",
    "M1 s o @ MX L=1u W=1u",
    "J1 s @ JX",
    "T1 s 0 @ Z0=50 TD=1n",
    "O1 s 0 @ R=1 L=1u C=1p LEN=1",
    "X1 @ cell",
    "X1 s @ three",
    "X1 @ cell k=2",
];

fn deck_with(card: &str) -> String {
    format!(
        "* nodes\nVS s 0 1\n{card}\nRo o 0 1k\nRa a 0 1k\n{MODELS}.model RX R\n\
         .subckt cell p n k=1\nRc p n {{k}}\n.ends\n\
         .subckt three x p n\nRd p n 1k\nRe x 0 1k\n.ends\n.op\n.end\n"
    )
}

#[test]
fn a_grouped_card_equals_its_spaced_form() {
    for card in CARDS {
        let result = |nodes: &str| {
            let deck = deck_with(&card.replace('@', nodes));
            let document =
                parse_netlist_document(&deck).unwrap_or_else(|error| panic!("{error}\n{deck}"));
            let component = &document.components[1];
            let sessions = [
                SimulationSession::from_netlist_strict(&deck, "nodes.cir"),
                SimulationSession::from_netlist(&deck),
            ]
            .map(|session| {
                let session = session.unwrap_or_else(|error| panic!("{error}\n{deck}"));
                let circuit = session.circuit();
                let nodes: Vec<_> = ["s", "a", "o"]
                    .map(|node| circuit.get_node_index(node))
                    .into();
                let bias = DCAnalysis::new()
                    .run(circuit)
                    .map_err(|error| error.to_string());
                (nodes, bias)
            });
            let fields = (component.pins.clone(), component.raw_fields.clone());
            (fields, component.payload.clone(), sessions)
        };
        let spaced = result("a o");
        for nodes in [
            "(a o)",
            "( a o )",
            "(a,o)",
            "(a, o)",
            "(a ,o)",
            "( a , o )",
            "a,o",
            "a, o",
            "a ,o",
            "a , o",
            "(a) (o)",
            "(a),(o)",
            "(a)(o)",
            "a,o,",
            "(a o),",
        ] {
            assert_eq!(result(nodes), spaced, "{card} with {nodes}");
        }
    }
    // A value or a model may follow the group directly.
    for (card, spaced) in [
        ("R1 (a o)1k", "R1 a o 1k"),
        ("V1 (a o)1", "V1 a o 1"),
        ("V1 a,o,1", "V1 a o 1"),
        ("X1 (a o)cell", "X1 a o cell"),
        ("X1 (a,o)cell", "X1 a o cell"),
        ("X1 (a) (o)cell", "X1 a o cell"),
        ("X1 (a,o),cell", "X1 a o cell"),
        ("Q1 (s a o 0) QX", "Q1 s a o 0 QX"),
        ("Q1 (s a o) 0 QX", "Q1 s a o 0 QX"),
        ("Q1 (s a o) QX", "Q1 s a o QX"),
        ("Q1 s,a,o,0 QX", "Q1 s a o 0 QX"),
        ("Q1 s,a,o, QX", "Q1 s a o QX"),
        ("Q1 (s a o , 0) QX", "Q1 s a o 0 QX"),
        ("E1 (o 0) (a 0) .5", "E1 o 0 a 0 .5"),
        ("S1 (o,0) (a,0) SX", "S1 o 0 a 0 SX"),
        ("M1 (s a o 0) MX", "M1 s a o 0 MX"),
        ("T1 (s 0) (a 0) Z0=50 TD=1n", "T1 s 0 a 0 Z0=50 TD=1n"),
    ] {
        let fields = |card: &str| {
            let deck = deck_with(card);
            for session in [
                SimulationSession::from_netlist_strict(&deck, "nodes.cir"),
                SimulationSession::from_netlist(&deck),
            ] {
                assert!(session.is_ok(), "{card}: {}", session.err().unwrap());
            }
            let document = parse_netlist_document(&deck).unwrap();
            let component = &document.components[1];
            (component.pins.clone(), component.raw_fields.clone())
        };
        assert_eq!(fields(card), fields(spaced), "{card}");
    }
}

#[test]
fn unclear_groups_are_errors() {
    for card in CARDS {
        for (nodes, refused) in [
            ("(a o", "(a"),
            ("a o)", "o)"),
            ("a )o(", ")o("),
            ("a(b o", "a(b"),
            ("((a o))", "((a"),
            ("(a (o))", "(o))"),
            ("() a o", "()"),
            ("a,,o", "a,,o"),
            (",a o", ",a"),
            ("(,a o)", "(,a"),
            ("(a o,)", "o,)"),
            ("net(a,1) o", "net(a,1)"),
            ("(a=1 o)", "(a=1"),
        ] {
            // After another node, the comma only separates the two.
            if nodes == ",a o" && !card[2..].starts_with(" @") {
                continue;
            }
            // On an X card this is a parameter.
            if nodes == "(a=1 o)" && card.starts_with('X') {
                continue;
            }
            let card = card.replace('@', nodes);
            let owner = card.split(' ').next().unwrap();
            check(&deck_with(&card), refused, owner, 3);
        }
    }
}

#[test]
fn groups_work_in_subcircuits_on_continuation_lines_and_in_steps() {
    let deck = |ports: &str, card: &str| {
        format!("* nodes\nVS s 0 1\nX1 (s,o) cell\nRo (o 0) 1k\n.subckt cell {ports}\n{card}\n.ends\n.op\n.end\n")
    };
    for (ports, card) in [
        ("p n", "R1 p n 1k"),
        ("(p n)", "R1 (p n) 1k"),
        ("p,n", "R1\n+ (p,\n+ n) 1k"),
        ("(p\n+ n)", "R1 p, n, 1k"),
        ("(p, n) k=1k", "R1 (p n) {k}"),
        ("p n", "E1 (n 0) (p,0) .5"),
        (
            "p n",
            "X2 (p n) inner\n.ends\n.subckt inner (a b)\nR1 (a b) 1k",
        ),
    ] {
        for session in [
            SimulationSession::from_netlist_strict(&deck(ports, card), "nodes.cir"),
            SimulationSession::from_netlist(&deck(ports, card)),
        ] {
            let session = session.unwrap_or_else(|error| panic!("{error}\n{}", deck(ports, card)));
            let voltages = DCAnalysis::new().run(session.circuit()).unwrap();
            let actual = voltages[session.circuit().get_node_index("o").unwrap() - 1];
            assert!(
                (actual - 0.5).abs() < 1e-5,
                "{actual}\n{}",
                deck(ports, card)
            );
        }
    }
    check(&deck("(p n", "R1 p n 1k"), "(p", ".SUBCKT cell", 5);
    check(&deck("p\n+ n)", "R1 p n 1k"), "n)", ".SUBCKT cell", 6);
    check(&deck("p,,n", "R1 p n 1k"), "p,,n", ".SUBCKT cell", 5);
    check(&deck("p n", "R1 (p n 1k"), "(p", "R1", 6);
    check(&deck("p n", "R1\n+ p\n+ n) 1k"), "n)", "R1", 8);
    let top = "* nodes\nVS s 0 1\nF1 0 o (POLY(1) VS) 0 5\nRo o 0 1k\n.op\n.end\n";
    check(top, "(POLY(1)", "F1", 3);

    let deck = "* step\n.param r=1k\nV1 (s 0) 2\nR1 (s,o) {r}\nR2 (o 0) 1k\n\
                .step param r list 1k 3k\n.op\n.end\n";
    let mut session = SimulationSession::from_netlist_strict(deck, "nodes.cir").unwrap();
    let o = session.circuit().get_node_index("o").unwrap() - 1;
    let RunOutput::ParameterSweep { result, .. } = session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected a parameter sweep");
    };
    for (row, expected) in result.node_voltages.iter().zip([1., 0.5]) {
        assert!((row[o] - expected).abs() < 1e-5, "{}", row[o]);
    }
}

#[test]
fn a_missing_space_after_the_name_is_named() {
    // The last three cards still have enough fields to load with wrong nodes.
    for card in [
        "R1(s o) 1k",
        "R1(s,o) 1k",
        "R1,s,o 1k",
        "D1(s,o) DX",
        "K1(L1,L2) .9",
        "S1(s,o) (s,0) SX",
        "V1(b,0) DC 2 AC 1",
        "B1(o,0) V = 2",
    ] {
        let name = card.split(' ').next().unwrap();
        check(&deck_with(card), name, name, 3);
        let error = SimulationSession::from_netlist(&deck_with(card));
        let error = error.err().unwrap().to_string();
        let end = format!(
            "invalid name '{name}', write a space after '{}'",
            &name[..2]
        );
        assert!(error.ends_with(&end), "{error}");
    }
}

#[test]
fn a_model_joined_to_other_text_is_an_error() {
    for (card, model) in [
        ("Q1 s,b,o,0,QX", "0,QX"),
        ("Q1 s b o 0,QX", "0,QX"),
        // ngspice 44.2 does not find such a model even when it is declared.
        ("Q1 s b o Q,1\n.model Q,1 NPN", "Q,1"),
        ("Q1 (s b o) (QX)", "(QX)"),
        ("Q1 (s b o 0) (QX)", "(QX)"),
        ("D1 (s o) (DX)", "(DX)"),
        ("D1 (s o) DX,", "DX,"),
        ("D1 s,o,DX,OFF", "DX,OFF"),
        ("D1 s o DX)", "DX)"),
        ("M1 (s b o 0) (MX) W=10u L=1u", "(MX)"),
        ("M1 (s b o 0),MX, W=10u L=1u", "MX,"),
        ("J1 (s b o) (JX)", "(JX)"),
    ] {
        let owner = card.split(' ').next().unwrap();
        check(&deck_with(card), model, owner, 3);
    }
    let deck = |call: &str| {
        format!(
            "* t\nV1 s 0 1\n{call}\nR1 s 0 1k\n.subckt cell s b\nQ1 s b 0 0,QX\n.ends\n.op\n.end\n"
        )
    };
    let call = SimulationSession::from_netlist(&deck("X1 s b cell"));
    let error = call.err().unwrap().to_string();
    assert!(error.contains("invalid field '0,QX' on 'X1.Q1'"), "{error}");
    // Compatibility import does not check the cards of an unused definition.
    assert!(SimulationSession::from_netlist(&deck("")).is_ok());
}

#[test]
fn balanced_names_and_other_operands_stay_valid() {
    for (deck, node, expected) in [
        ("Vx net(1) 0 2\nR1 net(1) Net-(D1-Pad1) 1k\nR2 Net-(D1-Pad1) 0 1k", "Net-(D1-Pad1)", 1.),
        ("V1 a 0 PULSE(2, 4, 1u, 1u, 1u, 5u, 20u)\nR1 a o 1k\nR2 o 0 1k", "o", 1.),
        ("V1 a 0 2\nB1 o 0 V={V(a,0)*3}\nR2 o 0 1k", "o", 6.),
        ("V1 a 0 2\nB1 o 0 V=V(a, 0) + 3\nR2 o 0 1k", "o", 5.),
        ("V1 a 0 2\nR1 a o {max(1k, 2)}\nR2 o 0 (1k)", "o", 1.),
        ("V1 a 0 2\nE1 o 0 POLY(1) (a,0) 0 5\nR2 o 0 1k", "o", 10.),
        ("V1 a 0 2\nE1 o 0 a 0 {max(1,5)}\nR2 o 0 1k", "o", 10.),
        ("V1 a 0 2\nX1 a pin(2) cell\nR2 pin(2) 0 1k\n.subckt cell in(1) out(1)\nR1 in(1) out(1) 1k\n.ends", "pin(2)", 1.),
        ("V1 q' 0 2\nE1 o 0 q' 0 5\nR2 o 0 1k", "o", 10.),
        ("V1 ~{Q} 0 2\nG1 0 o ~{Q} 0 5m\nR2 o 0 1k", "o", 10.),
        ("V1' a 0 2\nR1 a 0 1k\nH1 o 0 V1' 5k\nR2 o 0 1k", "o", -10.),
        ("V1 net(1) 0 2\nR1 (net(1) o) 1k\nR2 (o,0) 1k", "o", 1.),
        ("V1 a(1) 0 2\nR1 a(1) o 1k\nR2 o 0 1k\n.ic V(o)=1", "o", 1.),
    ] {
        let deck = format!("RC divider (two) nodes\n{deck}\n.op\n.end\n");
        // Only the permissive import detects a bare title.
        for session in [
            SimulationSession::from_netlist_strict(&format!(".TITLE {deck}"), "nodes.cir"),
            SimulationSession::from_netlist(&deck),
        ] {
            let session = session.unwrap_or_else(|error| panic!("{error}\n{deck}"));
            let voltages = DCAnalysis::new().run(session.circuit()).unwrap();
            let actual = voltages[session.circuit().get_node_index(node).unwrap() - 1];
            assert!((actual - expected).abs() < 1e-5, "{actual} {expected}\n{deck}");
        }
    }
}

#[test]
fn only_nodes_are_checked() {
    let import = |body: &str| {
        let deck = format!("* nodes\nV1 a 0 2\n{body}\nR2 o 0 1k\n.op\n.end\n");
        [
            SimulationSession::from_netlist_strict(&deck, "nodes.cir"),
            SimulationSession::from_netlist(&deck),
        ]
        .map(|session| session.err().map(|error| error.to_string()))
    };
    // Commas in these names or operands do not separate nodes.
    assert_eq!(
        import("X1 a o cell,1\n.subckt cell,1 p n\nR1 p n 1k\n.ends"),
        [None, None]
    );
    assert_eq!(
        import("X1 a o cell\n.subckt cell p n k={max(1, 2)}\nR1 p n 1k\n.ends"),
        [None, None]
    );
    // The definition has no parameter k. The comma is not the reason.
    for card in ["X1 a o cell PARAMS: k={max(1, 2)}\n.subckt cell p n\nR1 p n 1k\n.ends"] {
        for error in import(card) {
            let error = error.unwrap_or_else(|| panic!("accepted {card}"));
            assert!(!error.contains("invalid field"), "{card}: {error}");
        }
    }
}

#[test]
fn expressions_in_place_of_control_nodes_are_refused_where_used() {
    for (card, control) in [
        ("E1 o 0 VALUE={V(s, 0)}", "VALUE={V(s,"),
        ("G1 o 0 value = {V(s,0)}", "="),
        ("E1 o 0 VALUE {V(s,0)} 5", "{V(s,0)}"),
        ("E1 o 0 vol='V(s,0)*2'", "vol='V(s,0)*2'"),
        ("E1 o 0 VOL = 'V(s,0)*2'", "="),
        ("E1 o 0 'V(s,0)*2' 0 5", "'V(s,0)*2'"),
        ("G1 o 0 cur=V(s,0) 0 5", "cur=V(s,0)"),
        ("E1 o 0 TABLE {V(s)} = (0,0) (1,1)", "{V(s)}"),
        ("E1 o 0 TABLE V(s,0) = (0,0) (1,1)", "TABLE"),
        ("G1 o 0 TABLE V(s, 0) =(0,0) (1,1)", "TABLE"),
        ("E1 o 0 LAPLACE {V(s,0)} {5}", "{V(s,0)}"),
        ("S1 o 0 VOL={V(s, 0)} SX", "VOL={V(s,"),
        ("S1 o 0 x= (s,0) SX", "x="),
    ] {
        let name = &card[..2];
        let sessions = |cards: &str| {
            let deck = format!("* t\nVS s 0 2\nRo o 0 1k\n{cards}\n{MODELS}.op\n.end\n");
            [
                SimulationSession::from_netlist_strict(&deck, "nodes.cir"),
                SimulationSession::from_netlist(&deck),
            ]
            .map(|session| session.err().map(|error| error.to_string()))
        };
        let refused = |cards: &str, owner: &str| {
            sessions(cards).map(|error| {
                let error = error.unwrap_or_else(|| panic!("accepted {cards}"));
                let message = format!("unsupported expression '{control}' on '{owner}'");
                assert!(error.contains(&message), "{message}: {error}");
                error
            })
        };
        let [strict, _] = refused(card, name);
        assert!(strict.contains("nodes.cir:4: "), "{strict}");
        let definition = format!(".subckt cell o s\n{card}\n.ends");
        refused(&format!("X1 o s cell\n{definition}"), &format!("X1.{name}"));
        // A deck may include a library without calling this definition.
        assert_eq!(sessions(&definition), [None, None], "{card}");
    }
    // The gain is wrong here, not a node.
    let deck = "* t\nE1 o 0 s 0 {k == 1}\nRo o 0 1k\n.op\n";
    let error = SimulationSession::from_netlist(deck).err().unwrap();
    let error = error.to_string();
    assert!(!error.contains("unsupported expression"), "{error}");
    // A keyword must not become the first control node.
    for (card, node) in [
        ("E1 o 0 TABLE (s,0) 5", "(s,0)"),
        ("E1 o 0 TABLE, (s,0) 5", "(s,0)"),
        ("E1 o 0 LAPLACE (s) 5", "(s)"),
        ("E1 (o 0) FREQ (s 0) 5", "(s"),
        ("E1 o 0 VALUE V(s,0) 5", "V(s,0)"),
        ("G1 o 0 (s= 0 5", "(s="),
        ("G1 o 0 (s=1 0) 5", "(s=1"),
        ("S1 o 0 q' (0 SX", "(0"),
    ] {
        let deck = format!("* nodes\nVS s 0 1\n{card}\nRo o 0 1k\n{MODELS}.op\n.end\n");
        check(&deck, node, &card[..2], 3);
    }
    for card in [
        "E1 o 0 POLY=1 (s,0) 0 5",
        "E1 o 0 POLY 1 (s,0) 0 5",
        "E1 (o,0) POLY 1 (s,0),0 5",
        "E1 o,0,POLY{1} s 0 0 5",
    ] {
        let deck = format!("* nodes\nVS s 0 1\n{card}\nRo o 0 1k\n.op\n.end\n");
        assert!(SimulationSession::from_netlist(&deck).is_err(), "{card}");
        assert!(
            SimulationSession::from_netlist_strict(&deck, "t").is_err(),
            "{card}"
        );
    }
}

#[test]
fn a_title_that_reads_as_a_device_gets_a_hint() {
    // The permissive import used to add a floating resistor for this title.
    let title = "Resistor clamp (5 V, 1 A) test bench";
    let body = "V1 a 0 2\nR1 a 0 1k\n.op\n.end\n";
    let deck = format!("{title}\n{body}");
    check(&deck, "(5", "Resistor", 1);
    let message = |deck: &str| {
        SimulationSession::from_netlist(deck)
            .err()
            .unwrap()
            .to_string()
    };
    assert!(message(&deck).ends_with("(start a title with .TITLE or '*')"));
    let strict = SimulationSession::from_netlist_strict(&deck, "nodes.cir").err();
    assert!(strict.unwrap().to_string().ends_with("or '*')"));
    for title in [
        "Gain stage with A=10 version 2",
        "Example circuit for Vdd=5 run 3",
    ] {
        let deck = format!("{title}\n{body}");
        assert!(message(&deck).ends_with("or '*')"), "{}", message(&deck));
        let strict = SimulationSession::from_netlist_strict(&deck, "nodes.cir").err();
        assert!(strict.unwrap().to_string().ends_with("or '*')"));
    }
    // These have two plain nodes and add an unconnected device at most.
    for title in [
        "Diode clamp test (5V)",
        "Differential pair with NPN, 5V",
        "Quad op amp stage (LM324)",
    ] {
        let session = SimulationSession::from_netlist(&format!("{title}\n{body}"));
        assert!(session.is_ok(), "{}", session.err().unwrap());
    }
    // Later cards are no titles.
    assert!(!message(&format!("* clamp\n{deck}")).contains(".TITLE"));
    for prefix in [".TITLE ", "* "] {
        assert!(SimulationSession::from_netlist_strict(&format!("{prefix}{deck}"), "t").is_ok());
        assert!(SimulationSession::from_netlist(&format!("{prefix}{deck}")).is_ok());
    }
}

#[test]
fn a_grouped_card_on_the_first_line_may_be_the_title() {
    let body = "V1 a 0 2\nR2 a o 1k\nR3 o 0 1k\n.op\n.end\n";
    for (first, node) in [
        ("R1 (a o) 1k", "(a"),
        ("R1 a,o 1k", "a,o"),
        ("Resistor (10k, 1k) 2", "(10k,"),
        ("Cap (a) (b) 1", "(a)"),
    ] {
        for blank in ["", "\n", " \n\n"] {
            let deck = format!("{blank}{first}\n{body}");
            let line = blank.matches('\n').count() + 1;
            check(&deck, node, first.split(' ').next().unwrap(), line);
            for error in [
                SimulationSession::from_netlist_strict(&deck, "nodes.cir").err(),
                SimulationSession::from_netlist(&deck).err(),
            ] {
                let error = error.unwrap().to_string();
                assert!(
                    error.ends_with("(start a title with .TITLE or '*')"),
                    "{error}"
                );
            }
        }
        for prefix in [".TITLE t\n", "* t\n", "\n* t\n\n"] {
            let deck = format!("{prefix}{first}\n{body}");
            assert!(
                parse_netlist_document(&deck).unwrap().components.len() == 4,
                "{deck}"
            );
        }
    }
    // Only compatibility import recognizes a title without a marker.
    let document = parse_netlist_document(&format!("Rload (a,o) 1k\n{body}")).unwrap();
    assert_eq!(document.title, "Rload (a,o) 1k");
    assert_eq!(document.components.len(), 3);
    // Without digits in its nodes, this used to be a title and vanished.
    let deck = "* t\nRload (a,o) 1k\nV1 a 0 2\nR3 o 0 1k\n.op\n.end\n";
    let document = parse_netlist_document(deck).unwrap();
    assert_eq!(document.components.len(), 3);
    assert_eq!(document.components[0].pins, ["a", "o"]);
}

#[test]
fn a_diode_without_a_model_keeps_the_grouped_nodes_of_every_card() {
    // Such a diode sends the whole deck through the assembly of source text.
    let deck = "* t\nF1 (0,o) V1 2\nV1 (a 0) 1\nR1 (a b)1k\nD1 (b,0)\nR2 (o 0) 1k\n";
    let spaced = "* t\nF1 0 o V1 2\nV1 a 0 1\nR1 a b 1k\nD1 b 0\nR2 o 0 1k\n";
    let [grouped, plain] = [deck, spaced].map(|deck| {
        let document = parse_netlist_document(deck).unwrap();
        let circuit = assemble_document_with_source_fallback(&document)
            .unwrap()
            .circuit;
        let bias = DCAnalysis::new().run(&circuit).unwrap();
        // A sensed source before its card must not add nodes such as `(a`.
        assert_eq!(circuit.node_count(), 4);
        ["a", "b", "o"].map(|node| bias[circuit.get_node_index(node).unwrap() - 1])
    });
    assert_eq!(grouped, plain);
    assert!(plain[1] > 0.4 && plain[2].abs() > 0.1, "{plain:?}");
}

#[test]
fn an_error_names_the_instance_of_a_grouped_call() {
    let deck = "* t\nV1 s 0 1\nX1 (s 0)cell\n.subckt cell p n\nD1 p n Missing\n.ends\n.op\n.end\n";
    let error = SimulationSession::from_netlist_strict(deck, "t")
        .err()
        .unwrap();
    assert!(error.to_string().contains("(instance X1.D1)"), "{error}");
}

#[test]
fn an_edited_card_without_fields_is_an_error() {
    let deck = "* t\nX1 a cell\n.subckt cell p\nR1 p 0 1k\n.ends\n";
    let mut document = parse_netlist_document(deck).unwrap();
    document.subcircuits[0].body[0].fields.clear();
    let error = assemble_document(&document).err().unwrap().to_string();
    assert!(error.contains("got 0"), "{error}");
}
