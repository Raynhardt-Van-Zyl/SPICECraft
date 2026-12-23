use spice_core::engine::SimulationSession;
use spice_core::netlist::{assemble_document_with_source_fallback, NetlistDocument};
use spice_core::parser::parse_netlist;

#[test]
fn parser_skips_control_and_model_lines_during_assembly() {
    let circuit = parse_netlist(
        r#"
.control
run
.endc
.model dm d
V1 in 0 DC 1
R1 in 0 1k
.op
"#,
    )
    .unwrap();

    assert_eq!(circuit.elements().len(), 2);
}

/// Both devices used to load each port on its own, so the far end read 0 V.
#[test]
fn import_refuses_transmission_lines_in_both_modes() {
    for card in [
        "T1 a 0 b 0 50 1n",
        "T1 a 0 b 0 Z0=50 TD=1n",
        "O1 a 0 b 0 R=1 L=250n C=100p LEN=1",
        "O1 a 0 b 0 LINE",
    ] {
        let name = &card[..2];
        let top = format!("* t\nV1 a 0 1\nR1 b 0 50\n{card}\n.op\n.end\n");
        let nested = format!(
            "* t\nV1 a 0 1\nX1 a b cell\nR1 b 0 50\n.subckt cell a b\n{card}\n.ends\n.op\n.end\n"
        );
        for (deck, line) in [(&top, 4), (&nested, 6)] {
            let strict = SimulationSession::from_netlist_strict(deck, "t.cir");
            let strict = strict.err().expect(card).to_string();
            assert!(strict.contains(&format!("t.cir:{line}")), "{strict}");
            assert!(
                strict.contains(name) && strict.contains("transmission lines"),
                "{strict}"
            );
        }
        let source = assemble_document_with_source_fallback(&NetlistDocument::new(&top));
        let default = [&top, &nested].map(|deck| SimulationSession::from_netlist(deck).err());
        for error in default.into_iter().chain([source.err()]) {
            let error = error.expect(card).to_string();
            assert!(
                error.contains(name) && error.contains("transmission lines"),
                "{error}"
            );
        }
    }
}

/// Many titles start with T or O. A line card on the first line has a key
/// such as Z0, a common node or a number in its name and its fifth operand.
#[test]
fn a_title_that_starts_with_t_or_o_is_not_a_line() {
    let rest = "V1 a 0 2\nR1 a b 1k\nR2 b 0 1k\n.op\n.end\n";
    for title in [
        "TTL inverter stage driving a 50 ohm load",
        "Tank circuit driven from a 50 ohm source",
        "Operational amplifier with unity gain feedback",
        "Output stage of a class AB amplifier",
        "TL431 shunt regulator test circuit",
        "OP27 low noise preamplifier with gain 100",
        "Transistor amplifier with Vcc = 12 V supply",
        "Output 0 the load of stage",
    ] {
        let deck = format!("{title}\n{rest}");
        let session = SimulationSession::from_netlist(&deck).unwrap();
        assert_eq!(session.node_names(), ["a", "b"], "{title}");
        let error = SimulationSession::from_netlist_strict(&deck, "t.cir").err();
        let error = error.unwrap().to_string();
        assert!(
            error.contains("t.cir:1") && error.contains(".TITLE"),
            "{error}"
        );
    }
    for card in [
        "T1 a c d e 50 1n",
        "TLINE a 0 b 0 50 1n",
        "TLINE a c b d Z0=50",
        "OLINE a c b d LEN=1",
        "TLINE a c b d TD = 1n",
        "O1 a 0 b 0 LINE",
        "O1 a c b c LINE",
        "T1 a c b d {z}",
    ] {
        let error = SimulationSession::from_netlist(&format!("{card}\n{rest}")).err();
        let error = error.expect(card).to_string();
        assert!(error.contains("transmission lines"), "{error}");
    }
    // Only the first line of the deck can be a title without a mark.
    for card in ["Oline in gnd out gnd LOSSY", "Tline in ref out ref 50 1n"] {
        for start in ["* t\n", ".title t\n", "* t\n\n* x\n"] {
            let error = SimulationSession::from_netlist(&format!("{start}{card}\n{rest}")).err();
            let error = error.expect(card).to_string();
            assert!(error.contains("transmission lines"), "{error}");
        }
    }
}

/// `table()` used to return its second argument whatever the first one was.
#[test]
fn import_refuses_table_functions_in_both_modes() {
    const LOAD: &str = "R9 a 0 1k\n.op\n.end\n";
    for (line, body) in [
        (2, ".param k={table(2,0,10)}\nV1 a 0 {k}\n"),
        (2, "V1 a 0 {1+Table (2,0,10)}\n"),
        (3, "V1 a 0\n+ DC 'table(2,0,10)'\n"),
        (2, "B1 a 0 V=table(time,2,3)\n"),
        (
            5,
            "V1 a 0 1\nX1 a 0 cell\n.subckt cell p n\nR1 p n {table(1,1,1)}\n.ends\n",
        ),
    ] {
        let deck = format!("* t\n{body}{LOAD}");
        let error = SimulationSession::from_netlist_strict(&deck, "t").err();
        let error = error.expect(&deck).to_string();
        assert!(
            error.contains(&format!("t:{line}: ")) && error.contains("table()"),
            "{error}\n{deck}"
        );
        assert!(SimulationSession::from_netlist(&deck).is_err(), "{deck}");
    }
    // The older AC card used to read an unknown function as zero.
    for card in [
        "AC {table(2,1,10)}",
        "AC 1 'table(2,30,60)'",
        "AC {nosuch(1)}",
        "AC table(2,1,10)",
        "AC (table(2,1,10))",
        "AC 1+table(2,1,10)",
        "AC 1 -table(2,1,10)",
    ] {
        let deck = format!("* t\nV1 a 0 1\n{card}\nR1 a 0 1k\n.ac dec 1 1 10\n.end\n");
        let error = SimulationSession::from_netlist(&deck).err().expect(card);
        assert!(error.to_string().contains("on 'AC'"), "{error}");
    }
    // A word that is not a function call stays valid.
    let deck = "* the table (of loads)\nV1 table 0 1\nR1 table 0 1k ; table(1)\n\
                B1 b 0 V=V(table)\nR2 b table(1) 1k\n.op\n.end\n";
    SimulationSession::from_netlist_strict(deck, "t").unwrap();
    // Names in node fields, port lists and probes.
    for body in [
        "R1 (a ,table(1)) 1k\nR2 table(1) 0 1k\n.op\n",
        "R1 a table(1 1k\nR2 table(1 0 1k\nB1 b 0 V=V(a,table(1)\nR3 b 0 1\n.op\n",
    ] {
        let session =
            SimulationSession::from_netlist_strict(&format!("* t\nV1 a 0 1\n{body}"), "t");
        let error = session
            .err()
            .map(|error| error.to_string())
            .unwrap_or_default();
        assert!(!error.contains("table() is not"), "{error}");
    }
}
