//! Node fields with parentheses or commas, which ngspice reads as two nodes.
use spice_core::{
    analysis::DCAnalysis, engine::SimulationSession, netlist::assemble_document,
    parser::parse_netlist_document,
};

const MODELS: &str = ".model DX D\n.model QX NPN\n.model MX NMOS\n.model JX NJF\n\
                      .model SX SW(RON=1 ROFF=1MEG VT=1)\n.model WX CSW(RON=1 ROFF=1MEG IT=1m)\n";

fn check(deck: &str, node: &str, owner: &str, line: usize) {
    let message = format!("invalid node '{node}' on '{owner}'");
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

#[test]
fn every_device_card_refuses_grouped_nodes() {
    for card in [
        "R1 @ 1k",
        "C1 @ 1n",
        "L1 @ 1u",
        "V1 @ 1",
        "I1 @ 1m",
        "D1 @ DX",
        "B1 @ V=2",
        "F1 @ VS 2",
        "H1 @ VS 2",
        "W1 @ VS WX",
        "E1 @ s 0 2",
        "E1 o 0 @ 2",
        "E1 @ POLY(1) (s,0) 0 2",
        "E1 @ VALUE={V(s,0)}",
        "G1 @ s 0 2",
        "G1 o 0 @ 2",
        "G1 @ TABLE {V(s,0)} = (0,0) (1,1)",
        "S1 @ s 0 SX",
        "S1 o 0 @ SX",
        "Q1 s @ QX",
        "Q1 s @ 0 QX",
        "Q1 s 0 @ QX",
        "M1 s o @ MX",
        "J1 s @ JX",
        "T1 s 0 @ Z0=50 TD=1n",
        "O1 s 0 @ OX",
        "X1 @ cell",
    ] {
        for (nodes, refused) in [
            ("(a o)", "(a"),
            ("( a o )", "("),
            ("(a) (o)", "(a)"),
            ("((a o))", "((a"),
            ("(a o", "(a"),
            ("a o)", "o)"),
            ("a )o(", ")o("),
            ("a(b o", "a(b"),
            ("(a,o)", "(a,o)"),
            ("a,o", "a,o"),
            ("a, o", "a,"),
            ("a ,o", ",o"),
        ] {
            let card = card.replace('@', nodes);
            let owner = card.split(' ').next().unwrap();
            let deck = format!(
                "* nodes\nVS s 0 1\n{card}\nRo o 0 1k\nRa a 0 1k\n{MODELS}\
                 .subckt cell p n\nRc p n 1k\n.ends\n.op\n.end\n"
            );
            check(&deck, refused, owner, 3);
        }
    }
}

#[test]
fn grouped_nodes_are_found_in_subcircuits_and_on_continuation_lines() {
    let deck = |ports: &str, card: &str| {
        format!("* nodes\nVS s 0 1\nX1 s o cell\nRo o 0 1k\n.subckt cell {ports}\n{card}\n.ends\n.op\n.end\n")
    };
    check(&deck("(p n)", "R1 p n 1k"), "(p", ".SUBCKT cell", 5);
    check(&deck("p,n", "R1 p n 1k"), "p,n", ".SUBCKT cell", 5);
    check(&deck("p\n+ n)", "R1 p n 1k"), "n)", ".SUBCKT cell", 6);
    check(&deck("p n", "R1 (p n) 1k"), "(p", "R1", 6);
    check(&deck("p n", "R1\n+ p\n+ n) 1k"), "n)", "R1", 8);
    let top = "* nodes\nVS s 0 1\nR1 s\n+ (o) 1k\nRo o 0 1k\n.op\n.end\n";
    check(top, "(o)", "R1", 4);
    let top = "* nodes\nVS s 0 1\nF1 0 o (POLY(1) VS) 0 5\nRo o 0 1k\n.op\n.end\n";
    check(top, "(POLY(1)", "F1", 3);
    // The name takes the opening parenthesis.
    let top = "* nodes\nVS s 0 1\nR1(s o) 1k\nRo o 0 1k\n.op\n.end\n";
    check(top, "o)", "R1(s", 3);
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
    assert_eq!(import("Q1 a o 0 Q,1\n.model Q,1 NPN"), [None, None]);
    // Parameters are unsupported, but not because of the comma.
    for card in [
        "X1 a o cell PARAMS: k={max(1, 2)}\n.subckt cell p n\nR1 p n 1k\n.ends",
    ] {
        for error in import(card) {
            let error = error.unwrap_or_else(|| panic!("accepted {card}"));
            assert!(!error.contains("invalid node"), "{card}: {error}");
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
    // These read as grouped nodes, not as an expression.
    for (card, node) in [
        ("E1 o 0 TABLE (s,0) 5", "(s,0)"),
        ("E1 o 0 VALUE V(s,0) 5", "V(s,0)"),
        ("E1 o 0 s,0 {5}", "s,0"),
        ("G1 o 0 (s= 0 5", "(s="),
        ("S1 o 0 q' (0 SX", "(0"),
    ] {
        let deck = format!("* nodes\nVS s 0 1\n{card}\nRo o 0 1k\n{MODELS}.op\n.end\n");
        check(&deck, node, &card[..2], 3);
    }
}

#[test]
fn a_title_that_reads_as_a_device_gets_a_hint() {
    // The permissive import used to add a floating diode for this title.
    let title = "Diode clamp (5 V, 1 A) test bench";
    let body = "V1 a 0 2\nR1 a 0 1k\n.op\n.end\n";
    let deck = format!("{title}\n{body}");
    check(&deck, "(5", "Diode", 1);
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
    // Later cards are no titles.
    assert!(!message(&format!("* clamp\n{deck}")).contains(".TITLE"));
    for prefix in [".TITLE ", "* "] {
        assert!(SimulationSession::from_netlist_strict(&format!("{prefix}{deck}"), "t").is_ok());
        assert!(SimulationSession::from_netlist(&format!("{prefix}{deck}")).is_ok());
    }
}

#[test]
fn an_edited_card_without_fields_is_an_error() {
    let deck = "* t\nX1 a cell\n.subckt cell p\nR1 p 0 1k\n.ends\n";
    let mut document = parse_netlist_document(deck).unwrap();
    document.subcircuits[0].body[0].fields.clear();
    let error = assemble_document(&document).err().unwrap().to_string();
    assert!(error.contains("got 0"), "{error}");
}
