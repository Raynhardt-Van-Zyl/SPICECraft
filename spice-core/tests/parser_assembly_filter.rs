use spice_core::engine::SimulationSession;
use spice_core::netlist::{assemble_document_with_source_fallback, NetlistDocument};
use spice_core::parser::parse_netlist;
use spice_core::SpicError;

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
        for (error, line) in default.into_iter().zip([4, 6]) {
            let error = error.expect(card).to_string();
            assert!(names_line(&error, line), "{error}");
            assert!(
                error.contains(name) && error.contains("transmission lines"),
                "{error}"
            );
        }
        let error = source.err().expect(card).to_string();
        assert!(
            error.contains(name) && error.contains("transmission lines"),
            "{error}"
        );
    }
}

/// Many titles start with T or O. A line card on the first line has a key
/// such as Z0, two grounded ports or at least two values after its nodes.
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
        "OP27 low noise amp with 100 ohm input",
        "TL431 regulator with a divider 10k load",
        "T1 transformer model for the 50 Hz mains",
        "Output filter with R = 10 and C = 1u",
        "Output stage and driver and load",
        "Output to GND short circuit test",
        "Tank at 0 and resonance frequency",
        "Output stage shorted to GND",
        "Temperature sweep starting at 0 C",
        "Operational amplifier with gain of 10",
        "Test circuit for homework problem 3",
        "TL072 inverting amplifier with gain 10",
        "TL072 active filter cutoff frequency 1kHz",
        "TL494 buck converter 12 to 5",
        "Tuned amplifier with a 50 ohm Z0 match",
        "T1 a c b d 50",
        "T1 0 a 0 b 50",
        "T1 a c b d -50 1n",
        "T1 a c b d 50 -1n",
        "T1 a c b d LEN=1",
        "O1 a c b d Z0=50",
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
        "TLINE a c b d 50 1n",
        "tline a c b d z0=50 td=1n",
        "T1 a c b d .5k .1n",
        "TLINE a c b d Z0=50",
        "OLINE a c b d LEN=1",
        "TLINE a c b d TD = 1n",
        "O1 a 0 b 0 LINE",
        "O1 a gnd b gnd LINE",
        "O1 a GND b 0 LINE",
        "T1 a c b d {z} '2*t'",
    ] {
        let error = SimulationSession::from_netlist(&format!("{card}\n{rest}")).err();
        let error = error.expect(card).to_string();
        assert!(error.contains("transmission lines"), "{error}");
    }
    // The check for grouped nodes may come first.
    for card in ["O1 (a 0) (b 0) LOSSY", "Tline (a,0) (b,0) 50 1n"] {
        assert!(SimulationSession::from_netlist(&format!("{card}\n{rest}")).is_err());
    }
    // Only the first line of the deck can be a title without a mark.
    for card in ["Oline in ref out com LOSSY", "Tline in ref out com 50 ohm"] {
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
        (3, "V1 b 0 1\nB1 a 0 V={table(V(b),0,0,1,1)}\nR1 b 0 1\n"),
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
        let error = SimulationSession::from_netlist(&deck).err().expect(&deck);
        assert!(
            names_table_line(&error.to_string(), line),
            "{error}\n{deck}"
        );
    }
    // The older AC card used to read an unknown function as zero.
    for card in [
        "AC {table(2,1,10)}",
        "AC 1 'table(2,30,60)'",
        "AC {nosuch(1)}",
        "AC {missing}",
        "AC table(2,1,10)",
        "AC (table(2,1,10))",
        "AC 1+table(2,1,10)",
        "AC 1 -table(2,1,10)",
    ] {
        let deck = format!("* t\nV1 a 0 1\n{card}\nR1 a 0 1k\n.ac dec 1 1 10\n.end\n");
        let error = SimulationSession::from_netlist(&deck).err().expect(card);
        assert!(error.to_string().contains("on 'AC', line 3: "), "{error}");
    }
    // On the first line such words belong to a title.
    for title in [
        "AC gain(dB) plot",
        "AC V(out) and V(in)",
        "AC 'small signal' test",
    ] {
        let deck = format!("{title}\nV1 a 0 1\nR1 a 0 1k\n.op\n.end\n");
        SimulationSession::from_netlist(&deck).unwrap();
        let error = SimulationSession::from_netlist_strict(&deck, "t.cir").err();
        let error = error.expect(title).to_string();
        assert!(error.contains("t.cir:1: ambiguous"), "{error}");
        let deck = format!("* t\n{deck}");
        assert!(SimulationSession::from_netlist(&deck).is_err(), "{title}");
    }
    // A parameter may have a similar name.
    let deck = "* t\n.param table=2 table_gain=3\nV1 a 0 {2*table_gain+table}\nR1 a 0 1k\n.op\n";
    SimulationSession::from_netlist_strict(deck, "t").unwrap();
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

/// Whether the error is about this line and no other card is wrong.
fn names_line(error: &str, line: usize) -> bool {
    let is_first = |text: &str| text.starts_with(&format!("line {line}: "));
    error
        .split_once(": ")
        .is_some_and(|(_, text)| is_first(text))
        && !error.contains("(line")
}

/// Whether the error gives the line of a call of table(). It can also be about
/// another card.
fn names_table_line(error: &str, line: usize) -> bool {
    let note = ". The function table() is not supported";
    error.ends_with(&format!("{note} (line {line})"))
        || error.ends_with(note) && names_line(error, line)
}

/// The default mode stops at the first refused card, but it can list the
/// lines of all refused cards of the same name.
#[test]
fn a_refusal_in_the_default_mode_lists_the_lines() {
    const LOSSLESS: &str = "T1 a 0 b 0 50 1n";
    let refusal = |body: &str| {
        let deck = format!("* t\nV1 a 0 1\n{body}\nR9 a 0 1k\nR8 b 0 1k\n.op\n.end\n");
        SimulationSession::from_netlist(&deck).err().expect(body)
    };
    for (body, name, place) in [
        // One definition is reached directly and through another one.
        (
            format!("X1 a b q\nX2 a b c\n.subckt c a b\n{LOSSLESS}\n.ends\n.subckt q a b\nX9 a b c\n.ends"),
            "'X1.X9.T1'",
            "line 6",
        ),
        (
            format!("X1 a b c\n.subckt c a b\n{LOSSLESS}\n.ends\n.subckt d a b\n{LOSSLESS}\n.ends"),
            "'X1.T1'",
            "(lines 5 and 8)",
        ),
        (
            format!("{LOSSLESS}\nT2 a 0 b 0 50 1n\n.subckt c a b\nt1 a 0 b 0 50 1n\n.ends"),
            "'T1'",
            "(lines 3 and 6)",
        ),
        (
            format!("{LOSSLESS}\n").repeat(3),
            "'T1'",
            "(lines 3, 4 and 5)",
        ),
        (
            format!("{LOSSLESS}\n").repeat(12),
            "'T1'",
            "(lines 3, 4, 5, 6, 7, 8, 9, 10, 11, 12 and 2 more)",
        ),
        // A name can hold a dot or an apostrophe. T12 is another card.
        (
            "T1.T2 a 0 b 0 50 1n\nT12 a 0 b 0 50 1n".to_owned(),
            "'T1.T2'",
            "line 3",
        ),
        (
            "X1 a b c\n.subckt c a b\nT12 a 0 b 0 50 1n\nT'2 a 0 b 0 50 1n\n.ends"
                .to_owned(),
            "'X1.T12'",
            "line 5",
        ),
        ("T'2 a 0 b 0 50 1n".to_owned(), "'T'2'", "line 3"),
        ("R2 a 0 {table(1,0,0,1,1)}".to_owned(), "'R2'", "line 3"),
        // Strict import does not see a call without braces.
        (
            " * table(1,1,1)\nR2 a 0 table(1,1,1)\nR3 a 0 {table(1,2,1)}".to_owned(),
            "'R2'",
            "(lines 4 and 5)",
        ),
        (
            ".subckt c a\nR1 a 0 {table(1,1,1)}\n.ends\nR2 a 0 {table(1,1,1)}".to_owned(),
            "'R2'",
            "(lines 4 and 6)",
        ),
    ] {
        let error = refusal(&body).to_string();
        let is_placed = match place.strip_prefix("line ") {
            Some(line) => names_line(&error, line.parse().unwrap()),
            None => error.ends_with(place),
        };
        assert!(error.contains(name) && is_placed, "{error}\n{body}");
    }
    // The kind of the error stays.
    let error = refusal("X1 a c q=2\n.subckt c a PARAMS: q=1\nR1 a 0 {table(q,1,1)}\n.ends");
    assert!(
        matches!(&error, SpicError::Circuit(_)) && names_table_line(&error.to_string(), 5),
        "{error}"
    );
    // Not every error quotes the call or names it.
    for card in [
        "M1 a a 0 0 MX W={table(1,1,1)} L=1u\n.model MX NMOS",
        ".temp {table(1,0,0,1,1)}",
        "X1 a c\n.subckt c a PARAMS: x=1\n.model DM D(IS={table(x,2,3)})\nD1 a 0 DM\n.ends",
        "J1 a a 0 JX {table(1,1,1)}\n.model JX NJF",
        "C1 a 0 {table(1,1,1)} IC={nosuch}",
    ] {
        let line = 3 + card
            .lines()
            .position(|line| line.contains("table("))
            .unwrap();
        let error = refusal(card).to_string();
        assert!(names_table_line(&error, line), "{error}\n{card}");
    }
    // An error of a deck without such cards stays.
    let bare_model = ".model\nR1 a 0 {table(1,1,1)}";
    for card in ["R1 a 0 {nosuch}", "E1 b 0 VALUE={V(a)*V(a)}", bare_model] {
        let error = refusal(card).to_string();
        assert!(!error.contains("not supported (line"), "{error}");
    }
}
