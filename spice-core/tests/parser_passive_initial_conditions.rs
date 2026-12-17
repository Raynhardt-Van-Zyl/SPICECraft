use spice_core::{
    circuit::{
        elements::{Capacitor, Inductor, MutualInductor},
        Circuit,
    },
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    netlist::{
        assemble_document, assemble_document_with_source_fallback, ComponentPayload,
        NetlistDocument,
    },
    parser::{parse_netlist, parse_netlist_document, parse_prepared_netlist},
    SpicError,
};

fn device<'a, T: 'static>(circuit: &'a Circuit, name: &str) -> &'a T {
    circuit
        .elements()
        .iter()
        .find(|element| element.get_name() == name)
        .unwrap_or_else(|| panic!("missing {name}"))
        .as_any()
        .downcast_ref::<T>()
        .unwrap()
}

#[test]
fn typed_and_source_assembly_keep_signs_zero_and_omitted_initial_conditions() {
    let deck = "C1 out ref 1u IC=-2.5V\nL1 ref out 4mH iC = -250uA\n\
        C2 out 0 0 2n IC= +0 ; IC=5\nL2 out 0 1m IC =+3mA\n\
        C3 x 0 1p\nL3 x 0 2m\nK1 L1 L2 0.5\n";
    let prepared = parse_prepared_netlist(deck).unwrap().without_source_text();
    let mut document = prepared.document().clone();
    assert_eq!(
        document.components[0].payload,
        ComponentPayload::InitializedPassive {
            value: 1e-6,
            initial_condition: -2.5
        }
    );
    assert_eq!(
        document.components[4].payload,
        ComponentPayload::Passive { value: 1e-12 }
    );
    for card in &mut document.components {
        card.raw_fields.clear();
        card.source_line.clear();
    }
    // A model-less diode forces the legacy source fallback.
    let source = NetlistDocument::new(format!("{deck}D1 x 0\n"));
    let session = SimulationSession::from_prepared(prepared).unwrap();
    for circuit in [
        &parse_netlist(deck).unwrap(),
        &assemble_document(&document).unwrap().circuit,
        &assemble_document_with_source_fallback(&source)
            .unwrap()
            .circuit,
        session.circuit(),
    ] {
        let c = device::<Capacitor>(circuit, "C1");
        let l = device::<Inductor>(circuit, "L1");
        assert_eq!((c.value, c.initial_voltage), (1e-6, Some(-2.5)));
        assert_eq!((l.value, l.initial_current), (4e-3, Some(-250e-6)));
        assert_eq!((l.node_p, l.node_n), (c.node_n, c.node_p));
        let zero = device::<Capacitor>(circuit, "C2");
        assert_eq!((zero.value, zero.initial_voltage), (2e-9, Some(0.)));
        assert_eq!(
            device::<Inductor>(circuit, "L2").initial_current,
            Some(3e-3)
        );
        assert_eq!(device::<Capacitor>(circuit, "C3").initial_voltage, None);
        assert_eq!(device::<Inductor>(circuit, "L3").initial_current, None);
        assert_eq!(
            device::<MutualInductor>(circuit, "K1").mutual_inductance,
            Some(1e-3)
        );
    }
}

#[test]
fn expressions_survive_nested_subcircuits_and_zero_is_not_a_placeholder_before_ic() {
    let deck = ".PARAM scale=2 IC=0.5\nX1 out 0 Shell\n\
        .SUBCKT Shell p n\nX2 p n Cell\n.ENDS\n\
        .SUBCKT Cell p n\nC1 p n {scale * 2u} ic = {IC - scale}\n\
        L1 n p 'scale * 3m' IC='-IC * 2m'\nC2 p n 0 IC=IC\n.ENDS\n";
    let prepared = parse_prepared_netlist(deck).unwrap().without_source_text();
    let session = SimulationSession::from_prepared(prepared).unwrap();
    let circuit = session.circuit();
    let c = device::<Capacitor>(circuit, "X1.X2.C1");
    let l = device::<Inductor>(circuit, "X1.X2.L1");
    let zero = device::<Capacitor>(circuit, "X1.X2.C2");
    assert_eq!((c.value, c.initial_voltage), (4e-6, Some(-1.5)));
    assert_eq!((l.value, l.initial_current), (6e-3, Some(-1e-3)));
    assert_eq!((zero.value, zero.initial_voltage), (0., Some(0.5)));
    assert_eq!(l.node_p, 0);
    assert_eq!(Some(l.node_n), circuit.get_node_index("out"));
}

#[test]
fn prepared_trials_rebind_initial_expressions_without_changing_the_nominal_devices() {
    for (ic, valid) in [("{-2 * scale}", true), ("{1 / (scale - 2)}", false)] {
        let deck =
            format!(".PARAM scale=1\nV1 x 0 5\nC1 x 0 1u IC={ic}\n.STEP PARAM scale 1 3 1\n");
        let prepared = parse_prepared_netlist(&deck).unwrap().without_source_text();
        let mut session = SimulationSession::from_prepared(prepared).unwrap();
        let result = session.run(AnalysisRequest::Infer);
        if valid {
            let RunOutput::ParameterSweep { result, .. } = result.unwrap() else {
                panic!("expected parameter sweep");
            };
            assert_eq!(result.step_values, [1., 2., 3.]);
        } else {
            let error = result.unwrap_err().to_string();
            assert!(error.contains("C1") && error.contains("IC"), "{error}");
        }
        assert_eq!(
            device::<Capacitor>(session.circuit(), "C1").initial_voltage,
            Some(if valid { -2. } else { -1. })
        );
    }
}

#[test]
fn invalid_initial_conditions_fail_before_assembly_or_report_the_scoped_instance() {
    for card in [
        "R1 x 0 1k IC=1",
        "C1 x 0 IC=2",
        "L1 x 0 1m IC",
        "C1 x 0 1u IC=",
        "C1 x 0 1u IC=1 ic=2",
        "L1 x 0 1m IC=3 extra",
        "L1 x 0 1m TC=1",
        "C1 x 0 1u IC=NaN",
        "C1 x 0 1u IC=-inf",
        "L1 x 0 1m IC=1e999",
        "C1 x 0 1u IC=1e-999",
        "C1 x 0 1u IC=TIME",
        "L1 x 0 1m IC={V(x)}",
        "C1 x 0 1u IC=I(V1)",
        "L1 x 0 1m IC={1 / 0}",
        "C1 x 0 1u IC={unknown}",
    ] {
        let name = card.split_whitespace().next().unwrap();
        assert!(
            matches!(parse_netlist_document(card), Err(SpicError::Parse(message)) if message.contains(name)),
            "{card}"
        );
        let deck = format!("X1 x Cell\n.SUBCKT Cell x\n{card}\n.ENDS\n");
        let doc = parse_netlist_document(&deck).unwrap();
        assert!(
            matches!(assemble_document_with_source_fallback(&doc),
            Err(SpicError::Circuit(message)) if message.contains(&format!("X1.{name}"))),
            "{card}"
        );
    }
}

#[test]
fn edits_to_the_typed_payload_are_authoritative_even_with_valid_source_text() {
    let mut doc = parse_netlist_document("C1 x 0 1u IC=2\n").unwrap();
    doc.components[0].payload = ComponentPayload::InitializedPassive {
        value: 2e-6,
        initial_condition: -5.,
    };
    let assembled = assemble_document_with_source_fallback(&doc).unwrap();
    let c = device::<Capacitor>(&assembled.circuit, "C1");
    assert_eq!((c.value, c.initial_voltage), (2e-6, Some(-5.)));
    for (value, initial_condition) in [(1., f64::INFINITY), (f64::NAN, 0.)] {
        doc.components[0].payload = ComponentPayload::InitializedPassive {
            value,
            initial_condition,
        };
        assert!(matches!(assemble_document_with_source_fallback(&doc),
            Err(SpicError::Circuit(msg)) if msg.contains("C1") && msg.contains("finite")));
    }
}
