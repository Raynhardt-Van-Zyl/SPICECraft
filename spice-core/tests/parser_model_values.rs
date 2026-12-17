use spice_core::{
    circuit::elements::Diode,
    engine::SimulationSession,
    netlist::assemble_document_with_source_fallback,
    parser::{parse_netlist, parse_netlist_document},
    SpicError,
};

#[test]
fn model_cards_resolve_forward_globals_scales_and_expressions() {
    let deck = "* Parameterized diode
        D1 x 0 dm
        .model dm d( is = {scale * 1e-14}, n=MAX(1, 1.5), rs = '2kOhm / 2') ; ignored N=4
        .PARAM scale=2";
    let document = parse_netlist_document(deck).unwrap();
    assert_eq!(document.models[0].kind, "d");
    let diode = &document.models[0].parameters;
    assert_eq!(diode["IS"], 2e-14);
    assert_eq!(diode["N"], 1.5);
    assert_eq!(diode["RS"], 1000.0);

    let circuit = parse_netlist(deck).unwrap();
    let diode = circuit.elements()[0]
        .as_any()
        .downcast_ref::<Diode>()
        .unwrap();
    assert_eq!(diode.is, 2e-14);
    assert_eq!(diode.n, 1.5);
    assert_eq!(diode.rs, 1000.0);
}

#[test]
fn plain_and_parenthesized_models_share_the_same_numeric_syntax() {
    for suffix in [
        "VTO=-.8 KP=10u",
        "(VTO=-.8,KP=10u)",
        " ( VTO=-.8 , KP=10u )",
    ] {
        let deck = format!(".MODEL P PMOS {suffix}\n.MODEL G SW RON=1m ROFF=1MEG\n");
        let document = parse_netlist_document(&deck).unwrap();
        assert_eq!(document.models[0].parameters["VTO"], -0.8);
        assert_eq!(document.models[0].parameters["KP"], 1e-5);
        assert_eq!(document.models[1].parameters["RON"], 1e-3);
        assert_eq!(document.models[1].parameters["ROFF"], 1e6);
    }
}

#[test]
fn legacy_assembly_uses_the_same_model_values_as_native_assembly() {
    let deck = "D1 x 0 DM\nD2 y 0\n.model DM D(IS={BASE})\n.param BASE=2e-14\n";
    let document = parse_netlist_document(deck).unwrap();
    let assembly = assemble_document_with_source_fallback(&document).unwrap();
    let diode = assembly.circuit.elements()[0]
        .as_any()
        .downcast_ref::<Diode>()
        .unwrap();
    assert_eq!(diode.is, 2e-14);
}

#[test]
fn model_operands_must_be_finite_and_independent_of_circuit_state() {
    for operand in [
        "",
        "NaN",
        "Inf",
        "{UNKNOWN}",
        "TIME",
        "V(x)",
        "I(V1)",
        "1/0",
        "sqrt(-1)",
        "1e999",
        "1e-999",
        "1e+",
        "'1 + 2",
        "2.3.4",
        "2+",
        "{2 + 1",
        "2 false",
        "{if(1,1,TIME)}",
    ] {
        let deck = format!("D1 x 0 bad\n.MODEL bad D(IS=1e-12 EG={operand})\n");
        for result in [
            parse_netlist_document(&deck).map(|_| ()),
            SimulationSession::from_netlist(&deck).map(|_| ()),
        ] {
            let error = result.unwrap_err();
            let message = error.to_string();
            assert!(
                matches!(error, SpicError::Parse(_))
                    && message.contains("bad")
                    && message.contains("EG"),
                "{deck} -> {message}"
            );
        }
    }
}

#[test]
fn malformed_model_headers_and_parameter_lists_are_rejected() {
    for card in [
        ".model",
        ".model DM",
        ".model DM (IS=1p)",
        ".model DM D(IS=2p",
        ".model DM D IS",
        ".model DM D IS=1p N=",
        ".model DM D IS=1p N=1)",
        ".model DM D =1",
        ".model DM D IS==2",
    ] {
        assert!(
            matches!(parse_netlist_document(card), Err(SpicError::Parse(_))),
            "{card}"
        );
    }
}

#[test]
fn bare_model_diagnostics_are_deferred_only_for_prepared_parameter_decks() {
    for card in [".MODEL", ".MODEL; empty", ".MODEL ; no name"] {
        let deck = format!("V1 x 0 1\n{card}\n");
        assert!(parse_netlist_document(&deck).is_err());
        assert!(SimulationSession::from_netlist(&deck).is_err());
        let with_step = format!(".PARAM N=1\n.STEP PARAM N 1 2 1\n{deck}");
        assert!(parse_netlist_document(&with_step).is_err());
        assert!(SimulationSession::from_netlist(&with_step).is_ok());
    }
    let named = ".PARAM N=1\n.STEP PARAM N 1 2 1\nV1 x 0 1\n.MODEL named\n";
    assert!(SimulationSession::from_netlist(named).is_err());
}
