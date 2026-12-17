use spice_core::{
    circuit::{
        elements::{BJTModel, BJT},
        Circuit,
    },
    engine::SimulationSession,
    netlist::{assemble_document, assemble_document_with_source_fallback, NetlistDocument},
    parser::{parse_netlist, parse_netlist_document, parse_prepared_netlist},
    SpicError,
};

fn early_voltages(circuit: &Circuit, name: &str) -> (f64, f64) {
    let bjt = circuit
        .elements()
        .iter()
        .find(|element| element.get_name() == name)
        .unwrap()
        .as_any()
        .downcast_ref::<BJT>()
        .unwrap();
    (bjt.model.vaf, bjt.model.var)
}

#[test]
fn omitted_and_explicit_zero_early_voltages_disable_each_direction_independently() {
    let default = BJTModel::default();
    assert_eq!((default.vaf, default.var), (0., 0.));
    let circuit = parse_netlist(
        "Q1 c b 0 generic\nQ2 c b 0 plain\nQ3 c b 0 forward\nQ4 c b 0 reverse\n\
         .model plain pnp\n.model forward npn(VAF=-40 VAR=0)\n.model reverse pnp(VA=0 VB=-25)\n",
    )
    .unwrap();
    assert_eq!(early_voltages(&circuit, "Q1"), (0., 0.));
    assert_eq!(early_voltages(&circuit, "Q2"), (0., 0.));
    assert_eq!(early_voltages(&circuit, "Q3"), (-40., 0.));
    assert_eq!(early_voltages(&circuit, "Q4"), (0., -25.));
}

#[test]
fn last_alias_wins_before_the_model_is_shared_by_nested_instances() {
    let deck = "X1 c b pair\n.subckt pair p q\nQn p q 0 slow\nQp p q 0 fast\n.ends\n\
                .model slow NPN(VAF=1 va={base * 2} VB=5 VAR={-base})\n\
                .model fast pNp(va=-3 VaF=0 var=12\n+ vb='base / 2')\n.param base=60\n";
    let mut doc = parse_netlist_document(deck).unwrap();
    assert_eq!(doc.models[0].parameters["VA"], 120.);
    assert!(!doc.models[0].parameters.contains_key("VAF"));
    assert_eq!(doc.models[1].parameters["VB"], 30.);
    assert!(!doc.models[1].parameters.contains_key("VAR"));
    doc.source_text.clear();
    let prepared = parse_prepared_netlist(deck).unwrap().without_source_text();
    for session in [
        SimulationSession::from_document(&doc).unwrap(),
        SimulationSession::from_prepared(prepared).unwrap(),
    ] {
        assert_eq!(early_voltages(session.circuit(), "X1.Qn"), (120., -60.));
        assert_eq!(early_voltages(session.circuit(), "X1.Qp"), (0., 30.));
    }
}

#[test]
fn names_are_only_aliases_in_bipolar_models() {
    let doc = parse_netlist_document("D1 c 0 d\n.model d D(VA=1 VAF=2 VB=3 VAR=4)\n").unwrap();
    assert_eq!(doc.models[0].parameters.len(), 4);
}

#[test]
fn representable_reciprocals_keep_their_sign_in_flat_source_fallback() {
    // The model-less diode selects the legacy executable path.
    let raw =
        NetlistDocument::new("Q1 c b 0 early\nD1 c 0\n.model early pnp(VA=1e-308 VAR=-1e308)\n");
    let circuit = assemble_document_with_source_fallback(&raw)
        .unwrap()
        .circuit;
    assert_eq!(early_voltages(&circuit, "Q1"), (1e-308, -1e308));
}

#[test]
fn nonfinite_values_and_overflowing_reciprocals_are_rejected_for_both_spellings() {
    for key in ["VAF", "VAR", "VA", "VB"] {
        for value in ["1e-310", "-1e-310", "{1 / 0}", "1e999"] {
            let deck = format!("Q1 c b 0 early\n.model early npn({key}={value})\n");
            let Some(error) = parse_netlist(&deck).err() else {
                panic!("accepted {deck}");
            };
            assert!(error.to_string().contains(key), "{error}");
        }
        let mut doc = parse_netlist_document("Q1 c b 0 early\n.model early pnp\n").unwrap();
        for value in [
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::from_bits(1),
        ] {
            doc.models[0].parameters.insert(key.into(), value);
            assert!(matches!(
                assemble_document_with_source_fallback(&doc),
                Err(SpicError::Circuit(message)) if message.contains(key) && message.contains("finite reciprocal")
            ));
        }
    }
}

#[test]
fn typed_model_edits_take_precedence_over_the_original_alias() {
    let mut doc = parse_netlist_document("Q1 c b 0 early\n.model early npn(VA=8 VB=12)\n").unwrap();
    // Typed maps carry no ordering, so use the canonical key when both exist.
    doc.models[0].parameters.insert("VAF".into(), -3.);
    doc.models[0].parameters.insert("VAR".into(), 0.);
    let circuit = assemble_document(&doc).unwrap().circuit;
    assert_eq!(early_voltages(&circuit, "Q1"), (-3., 0.));
}
