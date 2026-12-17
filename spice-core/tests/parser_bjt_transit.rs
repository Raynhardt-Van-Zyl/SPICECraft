use spice_core::{
    circuit::{
        elements::{BJTModel, BJTPolarity, BJT},
        Circuit,
    },
    engine::SimulationSession,
    netlist::{assemble_document, assemble_document_with_source_fallback, NetlistDocument},
    parser::{parse_netlist, parse_netlist_document, parse_prepared_netlist},
    SpicError,
};

fn model<'a>(circuit: &'a Circuit, name: &str) -> &'a BJTModel {
    &circuit
        .elements()
        .iter()
        .find(|element| element.get_name() == name)
        .unwrap()
        .as_any()
        .downcast_ref::<BJT>()
        .unwrap()
        .model
}

#[test]
fn omitted_transit_times_default_to_zero_independently() {
    let default = BJTModel::default();
    assert_eq!((default.tf, default.tr), (0., 0.));
    let circuit = parse_netlist(
        "Q1 c b 0 generic\nQ2 c b 0 plain\nQ3 c b 0 forward\nQ4 c b 0 reverse\n\
         .model plain pnp\n.model forward npn(tf=125p)\n.model reverse pnp(tr=12n)\n",
    )
    .unwrap();
    for (name, expected) in [
        ("Q1", (0., 0.)),
        ("Q2", (0., 0.)),
        ("Q3", (125e-12, 0.)),
        ("Q4", (0., 12e-9)),
    ] {
        let m = model(&circuit, name);
        assert_eq!((m.tf, m.tr), expected, "{name}");
    }
}

#[test]
fn parameterized_transit_times_survive_hierarchical_assembly_without_source_text() {
    let deck = "X1 c b pair\n.subckt pair p q\nQn p q 0 fast\nQp p q 0 0 slow\n.ends\n\
                .model FAST NPN(TF={delay / 2} tr=0)\n\
                .model SLOW PNP(tf=delay, TR='4 * delay')\n.param delay=500p\n";
    let mut doc = parse_netlist_document(deck).unwrap();
    doc.source_text.clear();
    let prepared = parse_prepared_netlist(deck).unwrap().without_source_text();
    for session in [
        SimulationSession::from_document(&doc).unwrap(),
        SimulationSession::from_prepared(prepared).unwrap(),
    ] {
        let n = model(session.circuit(), "X1.Qn");
        let p = model(session.circuit(), "X1.Qp");
        assert_eq!((n.polarity, n.tf, n.tr), (BJTPolarity::Npn, 250e-12, 0.));
        assert_eq!((p.polarity, p.tf, p.tr), (BJTPolarity::Pnp, 500e-12, 2e-9));
    }
}

#[test]
fn invalid_transit_times_fail_in_typed_and_legacy_models() {
    for key in ["TF", "TR"] {
        for value in ["", "bad", "1e999", "{1/0}", "{missing + 1p}"] {
            let deck = format!("Q1 c b 0 delay\n.model delay npn({key}={value})\n");
            assert!(
                matches!(
                    parse_netlist_document(&deck),
                    Err(SpicError::Parse(message)) if message.contains(key)
                ),
                "{deck}"
            );
        }
        let deck =
            format!("Q1 c b 0 delay\n.model delay npn({key}={{base - 2n}})\n.param base=1n\n");
        assert!(matches!(
            parse_netlist(&deck),
            Err(SpicError::Circuit(message)) if message.contains(key)
        ));

        // A model-less diode forces the flat executable fallback.
        let flat = NetlistDocument::new(format!(
            "Q1 c b 0 delay\nD1 c 0\n.model delay pnp({key}=-1p)\n"
        ));
        assert!(matches!(
            assemble_document_with_source_fallback(&flat),
            Err(SpicError::Circuit(message)) if message.contains(key)
        ));

        // Editing a typed model must not recover the valid original text.
        let mut doc = parse_netlist_document(
            "X1 c b pair\n.subckt pair p q\nQ1 p q 0 delay\n.ends\n.model delay npn\n",
        )
        .unwrap();
        for value in [-1e-12, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            doc.models[0].parameters.insert(key.into(), value);
            for result in [
                assemble_document(&doc),
                assemble_document_with_source_fallback(&doc),
            ] {
                assert!(matches!(
                    result,
                    Err(SpicError::Circuit(message)) if message.contains(key) && message.contains("finite and nonnegative")
                ));
            }
        }
    }
}
