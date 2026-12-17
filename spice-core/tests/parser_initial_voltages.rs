use spice_core::{
    circuit::Circuit,
    engine::SimulationSession,
    netlist::{assemble_document, assemble_document_with_source_fallback, NetlistDocument},
    parser::{parse_netlist, parse_netlist_document, parse_netlist_full, parse_prepared_netlist},
    SpicError,
};

fn initial(circuit: &Circuit, node: &str) -> Option<f64> {
    circuit.initial_voltage(circuit.get_node_index(node).unwrap())
}

#[test]
fn ordered_node_assignments_resolve_later_parameters_and_survive_materialization() {
    let deck = "R1 out mid 1k\nC1 mid 0 1n\nR2 tap 0 1k\n\
                .ic v(Out)=-500mV V ( mid ) = {max(base, 1) * 2}, v(tap) = offset\n\
                .Ic V(MID) = 'base + 1' v(ouT)= {base - offset}; V(tap)=99\n\
                .param base=2 offset=250m\n.TRAN 1u 1m UIC\n";
    let mut document = parse_netlist_document(deck).unwrap();
    assert_eq!(
        document.initial_voltages,
        [
            ("Out".to_owned(), -0.5),
            ("mid".to_owned(), 4.),
            ("tap".to_owned(), 0.25),
            ("MID".to_owned(), 3.),
            ("ouT".to_owned(), 1.75),
        ]
    );
    document.source_text.clear();
    let prepared = parse_prepared_netlist(deck).unwrap().without_source_text();
    for session in [
        SimulationSession::from_document(&document).unwrap(),
        SimulationSession::from_prepared(prepared).unwrap(),
        SimulationSession::from_parsed(parse_netlist_full(deck).unwrap()).unwrap(),
        SimulationSession::from_netlist(deck).unwrap(),
    ] {
        let c = session.circuit();
        assert_eq!(initial(c, "out"), Some(1.75));
        assert_eq!(initial(c, "mid"), Some(3.));
        assert_eq!(initial(c, "tap"), Some(0.25));
        assert_eq!(initial(c, "0"), None);
    }
}

#[test]
fn top_level_assignments_resolve_after_hierarchy_expansion() {
    let deck = ".IC V(x2.internal)=-2 V(in)=500m\n\
                X1 in Cell\nX2 in Cell\n.subckt Cell n\n\
                R1 n internal 1k\nC1 internal 0 1u\n.ends\n";
    let c = parse_netlist(deck).unwrap();
    assert_eq!(initial(&c, "in"), Some(0.5));
    assert_eq!(initial(&c, "X1.internal"), None);
    assert_eq!(initial(&c, "X2.internal"), Some(-2.));
}

#[test]
fn edited_and_cleared_assignments_override_source_even_on_legacy_fallback() {
    // A model-less diode takes the legacy flat path. The resistor alone
    // also checks typed reassembly of a source-only document.
    for extra in ["", "D1 out 0\n"] {
        let deck = format!("R1 out 0 1k\n{extra}.IC V(out)=1\n");
        let mut raw = NetlistDocument::new(&deck);
        let read = |doc: &NetlistDocument| {
            let assembled = assemble_document_with_source_fallback(doc).unwrap();
            initial(&assembled.circuit, "out")
        };
        assert_eq!(read(&raw), Some(1.));
        raw.initial_voltages.push(("OUT".into(), -0.5));
        assert_eq!(read(&raw), Some(-0.5));

        let mut typed = parse_netlist_document(&deck).unwrap();
        typed.source_text = deck.replace("V(out)", "V(stale)");
        typed.initial_voltages = vec![("Out".into(), 3.)];
        assert_eq!(read(&typed), Some(3.));
        typed.initial_voltages.clear();
        assert_eq!(read(&typed), None);
        typed.initial_voltages.push(("out".into(), f64::NAN));
        assert!(assemble_document_with_source_fallback(&typed).is_err());
    }
}

#[test]
fn malformed_initial_voltages_are_rejected_before_assembly() {
    for card in [
        ".IC",
        ".ic; empty",
        ".IC a=1",
        ".IC I(R1)=1",
        ".IC V()=0",
        ".IC V(a,b)=1",
        ".IC V(a,0)=1",
        ".IC V(a b)=1",
        ".IC V(a=1",
        ".IC V(a) 1",
        ".IC V(a)=",
        ".IC V(a)=1 2",
        ".IC V(a)=1 V(b)",
        ".IC V(a)=1V(b)=2",
        ".IC V(a)=1,,V(b)=2",
        ".IC V(a)={missing}",
        ".IC V(a)={1/0}",
        ".IC V(a)=1e999",
        ".IC V(a)=NaN",
        ".IC V(a)=TIME",
        ".IC V(a)=V(b)",
        ".IC V(a)={2 + 3",
        ".IC V(a)='unterminated",
        ".subckt local a\n.IC V(a)=1\n.ends",
    ] {
        let deck = format!("R1 a b 1k\nR2 b 0 1k\n{card}\n");
        assert!(
            matches!(parse_netlist_document(&deck), Err(SpicError::Parse(message)) if message.contains(".IC")),
            "{card}"
        );
        assert!(
            matches!(parse_prepared_netlist(&deck), Err(SpicError::Parse(message)) if message.contains(".IC")),
            "{card}"
        );
    }
}

#[test]
fn unknown_nodes_and_invalid_ground_are_checked_against_the_assembled_circuit() {
    for assignment in ["V(unknown)=1", "V(0)=1"] {
        let deck = format!("R1 out 0 1k\n.IC {assignment}\n");
        let document = parse_netlist_document(&deck).unwrap();
        assert!(
            matches!(assemble_document(&document), Err(SpicError::Circuit(message)) if message.contains(".IC"))
        );
        assert!(assemble_document_with_source_fallback(&document).is_err());
    }
}

#[test]
fn control_commands_do_not_change_initial_voltages() {
    let deck = "R1 out 0 1k\n.IC V(out)=1\n.control\n.ic v(out)=9\n.ic ignored\nrun\n.endc\n";
    let parsed = parse_netlist_full(deck).unwrap();
    assert_eq!(initial(&parsed.circuit, "out"), Some(1.));
    assert_eq!(parsed.control_block.unwrap().commands.len(), 1);
}
