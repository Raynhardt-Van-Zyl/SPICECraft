use spice_core::{
    circuit::{elements::Resistor, Circuit},
    engine::SimulationSession,
    netlist::{assemble_document_with_source_fallback, ComponentPayload, ResistorSpec},
    parser::{parse_netlist_document, parse_prepared_netlist},
    SpicError,
};

fn resistor<'a>(circuit: &'a Circuit, name: &str) -> &'a Resistor {
    circuit
        .elements()
        .iter()
        .find(|element| element.get_name() == name)
        .unwrap()
        .as_any()
        .downcast_ref::<Resistor>()
        .unwrap()
}

#[test]
fn coefficient_expressions_keep_the_last_assignment_and_explicit_zero() {
    let deck = "R1 a 0 0 {base / 2} TC=1m tc1 = {max(slope, 1m) * 2} ; ignored\n\
                + TC2 = 'min(slope, 0) - 10u'\n\
                R2 b 0 base TC1=1m,TC2=10u, tC = 0 tc2=0\n\
                R3 c 0 'base + 1k' Tc2=-2u\n.param base=2k slope=3m\n";
    let doc = parse_netlist_document(deck).unwrap();
    for (component, (value, tc1, tc2)) in doc.components.iter().zip([
        (1000., Some(0.006), Some(-10e-6)),
        (2000., Some(0.), Some(0.)),
        (3000., None, Some(-2e-6)),
    ]) {
        assert_eq!(
            component.payload,
            ComponentPayload::TemperatureResistor(ResistorSpec {
                value,
                model: None,
                tc1,
                tc2,
            })
        );
    }
}

#[test]
fn declared_models_can_precede_or_follow_a_value_in_source_free_decks() {
    for (kind, params, key) in [
        ("R", "TC=1m TC1={slope / 2}", "TC1"),
        ("rEs", "Tc1=1m tc={slope / 2}", "TC"),
    ] {
        let deck = format!(
            "R1 a 0 {{base / 2}} heat\nR2 b 0 hEaT 'base + 10' TC=0\n\
             .model HeAt {kind}({params} TC2=10u TNOM=20)\n\
             .param base=2k slope=6m\n.temp 37\n"
        );
        let mut doc = parse_netlist_document(&deck).unwrap();
        assert_eq!(doc.models[0].parameters.len(), 3);
        assert_eq!(doc.models[0].parameters[key], 0.003);
        for (index, value, tc1) in [(0, 1000., None), (1, 2010., Some(0.))] {
            assert_eq!(
                doc.components[index].payload,
                ComponentPayload::TemperatureResistor(ResistorSpec {
                    value,
                    model: Some("HEAT".into()),
                    tc1,
                    tc2: None,
                })
            );
        }
        doc.source_text.clear();
        for component in &mut doc.components {
            component.raw_fields.clear();
            component.source_line.clear();
        }
        let prepared = parse_prepared_netlist(&deck).unwrap().without_source_text();
        for session in [
            SimulationSession::from_document(&doc).unwrap(),
            SimulationSession::from_prepared(prepared).unwrap(),
        ] {
            for (name, tc1) in [("R1", 0.003), ("R2", 0.)] {
                let part = resistor(session.circuit(), name);
                assert_eq!((part.tc1, part.tc2, part.tnom), (tc1, 10e-6, 20.));
                assert_eq!(part.temperature_c, 37.);
            }
        }
    }
}

#[test]
fn complete_scalar_expressions_win_over_a_matching_model_name() {
    let doc = parse_netlist_document(
        "R1 a 0 gain\nR2 b 0 gain + 2\nR3 c 0 0 1k\n\
         .param gain=10\n.model gain R(TC=1m)\n.model other D(TC=1 TC1=2)\n",
    )
    .unwrap();
    for (component, value) in doc.components.iter().zip([10., 12., 1000.]) {
        assert_eq!(component.payload, ComponentPayload::Passive { value });
    }
    // TC and TC1 are aliases only in resistor models.
    assert_eq!(doc.models[1].parameters.len(), 2);
}

#[test]
fn malformed_resistance_or_coefficient_cannot_be_hidden_by_a_model_or_override() {
    for operands in [
        "warm",
        "missing 1k",
        "1k missing",
        "warm 1k trailing",
        "1k warm warm",
        "bad warm TC=0",
        "TC=1m",
        "1k TC=",
        "1k TC=1m,2u",
        "1k TC=1m 2u",
        "1k TC={missing} TC1=1m",
        "1k TC1=1m TC2=NaN",
        "1k TC2=1e-999",
        "1k TC1=1e999",
        "1k TC2={V(in)}",
        "1k TC=TIME",
        "1k TC2='1 / 0'",
        "1k TC3=1m",
        "1k warm TNOM=20",
        "1k TEMP=20",
        "1k DTEMP=20",
        "1k TC=1m IC=1",
    ] {
        let deck = format!("Rbad in 0 {operands}\n.model warm R(TC=1m)\n");
        assert!(
            matches!(parse_netlist_document(&deck),
                Err(SpicError::Parse(message)) if message.contains("Rbad")),
            "{operands}"
        );
    }
}

#[test]
fn typed_coefficient_edits_take_precedence_over_the_original_card() {
    let mut doc = parse_netlist_document("R1 in 0 1k TC=1m\n.temp 57\n").unwrap();
    let ComponentPayload::TemperatureResistor(spec) = &mut doc.components[0].payload else {
        panic!("expected typed temperature coefficients");
    };
    spec.tc1 = Some(-0.01);
    let assembled = assemble_document_with_source_fallback(&doc).unwrap();
    let part = resistor(&assembled.circuit, "R1");
    assert_eq!(part.tc1, -0.01);
}
