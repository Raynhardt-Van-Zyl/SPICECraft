use spice_core::{
    analysis::DCAnalysis,
    circuit::{Circuit, NodeTable},
    engine::{default_output_node, real_node_value, AnalysisRequest, RunOutput, SimulationSession},
    netlist::{assemble_document_with_source_fallback, NetlistDocument},
    parser::{parse_netlist, parse_netlist_document, parse_netlist_full, parse_prepared_netlist},
    SpicError,
};

#[test]
fn mixed_case_terminals_share_one_net_across_session_constructors() {
    let deck = "V1 input 0 1\nR1 INPUT out 1k\nR2 out 0 1k\n.op";
    let mut document = parse_netlist_document(deck).unwrap();
    document.source_text.clear();
    let prepared = parse_prepared_netlist(deck).unwrap().without_source_text();
    for mut session in [
        SimulationSession::from_netlist(deck).unwrap(),
        SimulationSession::from_document(&document).unwrap(),
        SimulationSession::from_prepared(prepared).unwrap(),
        SimulationSession::from_parsed(parse_netlist_full(deck).unwrap()).unwrap(),
    ] {
        let RunOutput::OperatingPoint { nodes, voltages } =
            session.run(AnalysisRequest::Infer).unwrap()
        else {
            panic!("expected an operating point");
        };
        assert_eq!(nodes, ["input", "out"]);
        let c = session.circuit();
        assert_eq!(c.get_node_index("InPuT"), Some(1));
        let midpoint = real_node_value(c, &voltages, "OUT").unwrap();
        assert!((midpoint - 0.5).abs() < 1e-9, "{midpoint}");
        assert_eq!(session.circuit_mut().get_or_create_node("OuT"), 2);
        assert_eq!(session.node_names(), nodes);
    }
}

#[test]
fn first_terminal_spelling_survives_forward_source_lookup_and_measurement() {
    let deck = "R1 InPuT OuT 1k\nR2 OUT 0 1k\nV1 input 0 1\n\
                B1 Tap 0 V={V(oUt)}\n.IC V(OUT)=2\n\
                .DC V1 0 2 1\n.meas dc peak MAX V(tAP)\n";
    let prepared = parse_prepared_netlist(deck).unwrap().without_source_text();
    let mut session = SimulationSession::from_prepared(prepared).unwrap();
    assert_eq!(session.node_names(), ["InPuT", "OuT", "Tap"]);
    assert_eq!(default_output_node(session.circuit()), "OuT");
    assert_eq!(session.circuit().initial_voltage(2), Some(2.0));
    let RunOutput::Measurements { results, .. } = session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected the DC measurement");
    };
    assert_eq!(results.len(), 1);
    assert!((results[0].value - 1.).abs() < 1e-9);
}

#[test]
fn parameter_trials_keep_the_same_node_columns_without_source_text() {
    let deck = ".param drive=2\nR1 OuT Feed 1k\nV1 FEED 0 {drive}\nR2 OUT 0 1k\n\
                .step param drive 1 3 1\n.op\n";
    let prepared = parse_prepared_netlist(deck).unwrap().without_source_text();
    let mut session = SimulationSession::from_prepared(prepared).unwrap();
    let RunOutput::ParameterSweep { nodes, result, .. } =
        session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected a parameter sweep");
    };
    // The voltage-source prepass still reserves Feed's index first.
    assert_eq!(nodes, ["Feed", "OuT"]);
    assert_eq!(result.step_values, [1., 2., 3.]);
    for (row, drive) in result.node_voltages.iter().zip(result.step_values) {
        assert_eq!(row.len(), 2);
        assert_eq!(row[0], drive);
        assert!((row[1] - drive / 2.).abs() < 1e-9);
    }
}

#[test]
fn mixed_case_hierarchy_shares_external_pins_and_preserves_private_names() {
    let deck = "V1 Supply 0 3\nXone SUPPLY Top\nXtwo supply top\n\
                .subckt Top port\nXchild PORT Cell\n.ends\n\
                .subckt Cell A\nR1 a Mid 1k\nR2 MID 0 1k\n.ends\n";
    let session = SimulationSession::from_netlist(deck).unwrap();
    assert_eq!(
        session.node_names(),
        ["Supply", "Xone.Xchild.Mid", "Xtwo.Xchild.Mid"]
    );
    let c = session.circuit();
    let values = DCAnalysis::new().run(c).unwrap();
    for local in ["XONE.xchild.MID", "xtwo.xCHILD.mid"] {
        assert!((real_node_value(c, &values, local).unwrap() - 1.5).abs() < 1e-9);
    }
    for conflict in [
        format!("R3 xone.xCHILD.mid 0 1k\n{deck}"),
        format!("{deck}R3 xONE.xchild.mid 0 1k\n"),
    ] {
        assert!(
            matches!(parse_netlist(&conflict), Err(SpicError::Circuit(e)) if e.contains("collides"))
        );
    }
}

#[test]
fn pin_order_and_lookahead_do_not_change_hierarchical_spelling() {
    let deck = "X1 InPin INPIN Cell\n.subckt Cell a b\n\
                R2 b 0 1k\nR1 a 0 1k\n\
                F1 out 0 Vsense 1\nR3 Local 0 1k\nR4 out 0 1k\nVsense LOCAL 0 2\n.ends\n";
    let session = SimulationSession::from_netlist(deck).unwrap();
    assert_eq!(session.node_names(), ["InPin", "X1.out", "X1.Local"]);
    let c = session.circuit();
    let values = DCAnalysis::new().run(c).unwrap();
    assert!((real_node_value(c, &values, "x1.OUT").unwrap() - 2.).abs() < 1e-9);
}

#[test]
fn legacy_flat_fallback_uses_the_same_node_identity() {
    // A model-less diode requires the executable fallback.
    let deck = "F1 tap 0 V1 1\nRload tap 0 1k\n\
                R1 in Out 1k\nR2 OUT 0 1k\nV1 IN 0 1\nD1 0 0\n";
    let assembly = assemble_document_with_source_fallback(&NetlistDocument::new(deck)).unwrap();
    let c = &assembly.circuit;
    assert_eq!(c.node_count(), 4);
    assert_eq!(c.node_name(c.get_node_index("IN").unwrap()), Some("in"));
    assert_eq!(c.node_name(c.get_node_index("oUt").unwrap()), Some("Out"));
    let values = DCAnalysis::new().run(c).unwrap();
    assert!((real_node_value(c, &values, "OUT").unwrap() - 0.5).abs() < 1e-9);
}

#[test]
fn only_gnd_shares_node_0_and_non_ascii_names_stay_distinct() {
    let circuit = parse_netlist("R1 Gnd a 1k\nR2 a 00 1k\nR3 Äa äA 1k\n").unwrap();
    assert_eq!(circuit.node_count(), 5);
    assert_eq!(circuit.get_node_index("0"), Some(circuit.ground_node()));
    assert_eq!(circuit.get_node_index("GND"), Some(circuit.ground_node()));
    assert_eq!(circuit.node_name(0), Some("0"));
    assert_eq!(circuit.get_node_index("00"), Some(2));
    assert_eq!(circuit.get_node_index("ÄA"), Some(3));
    assert_eq!(circuit.get_node_index("äa"), Some(4));
}

#[test]
fn two_sources_cannot_drive_case_variants_to_different_voltages() {
    let circuit = parse_netlist("VA input 0 2\nVB INPUT 0 3\nB1 out 0 V={V(Input)}\n").unwrap();
    assert_eq!(circuit.node_count(), 3);
    assert!(matches!(
        DCAnalysis::new().run(&circuit),
        Err(SpicError::SingularMatrix)
    ));
}

#[test]
fn programmatic_tables_and_circuits_can_still_use_case_distinct_names() {
    let mut table = NodeTable::new();
    assert_ne!(table.create("a"), table.get_or_create("A"));
    let mut circuit = Circuit::new("programmatic");
    let a = circuit.get_or_create_node("Out");
    let b = circuit.get_or_create_node("OUT");
    assert_ne!(a, b);
    assert_eq!(circuit.get_node_index("out"), None);
    assert!(circuit.set_initial_voltages(&[("out".into(), 1.)]).is_err());
}
