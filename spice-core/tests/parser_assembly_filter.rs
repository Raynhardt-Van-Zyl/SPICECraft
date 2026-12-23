use spice_core::engine::SimulationSession;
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
        // The diode without a model selects the assembly of source text.
        let text = format!("* t\nV1 a 0 1\nR1 b 0 50\nD1 b 0\n{card}\n.op\n.end\n");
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
        for deck in [&top, &text, &nested] {
            let error = SimulationSession::from_netlist(deck)
                .err()
                .expect(card)
                .to_string();
            assert!(
                error.contains(name) && error.contains("transmission lines"),
                "{error}"
            );
        }
    }
}

/// `table()` used to return its second argument whatever the first one was.
#[test]
fn import_refuses_table_functions_in_both_modes() {
    for deck in [
        "* t\n.param k={table(2,0,10)}\nV1 a 0 {k}\nR1 a 0 1k\n.op\n.end\n",
        "* t\nV1 a 0 {table(2,0,10)}\nR1 a 0 1k\n.op\n.end\n",
        "* t\nV1 s 0 2\nR2 s 0 1k\nB1 a 0 V=table(V(s),0,10)\nR1 a 0 1k\n.op\n.end\n",
    ] {
        assert!(
            SimulationSession::from_netlist_strict(deck, "t").is_err(),
            "{deck}"
        );
        assert!(SimulationSession::from_netlist(deck).is_err(), "{deck}");
    }
}
