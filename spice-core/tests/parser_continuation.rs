use spice_core::{
    circuit::{
        elements::{Capacitor, Diode, Inductor, SourceWaveform, VoltageSource},
        Circuit,
    },
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    netlist::{
        assemble_document, assemble_document_with_source_fallback, AnalysisSpec, ComponentPayload,
        NetlistDocument,
    },
    parser::{parse_netlist_document, parse_netlist_full, parse_prepared_netlist, ControlCommand},
    SpicError,
};

fn device<'a, T: 'static>(circuit: &'a Circuit, name: &str) -> &'a T {
    circuit
        .elements()
        .iter()
        .find(|item| item.get_name() == name)
        .unwrap()
        .as_any()
        .downcast_ref()
        .unwrap()
}

#[test]
fn comments_end_at_physical_line_breaks_and_source_keeps_the_original_lines() {
    let lines = [
        ".title continued model",
        ".param ratio=2 ; this comment ends before the next assignment",
        "",
        "  * full-line comment",
        "  ; full-line comment",
        "\t+  scale= {ratio * 1p}",
        "D1 out 0 DM",
        ".model DM D(IS=1p; ignore the rest, including this )",
        "   + CJO={scale} ; TT=1",
        "  ",
        "  * another comment",
        "  +TT=3n",
        "+ RS=10) ; retained in the source",
    ];
    let deck = lines.join("\r\n") + "\r\n";
    let mut document = parse_netlist_document(&deck).unwrap();
    assert_eq!(document.source_text, lines.join("\n"));
    assert_eq!(document.title, "continued model");
    assert_eq!(document.parameters.scalars["SCALE"], 2e-12);
    assert_eq!(document.components.len(), 1);
    assert_eq!(document.models.len(), 1);
    let params = &document.models[0].parameters;
    assert_eq!(
        (params["IS"], params["CJO"], params["TT"], params["RS"]),
        (1e-12, 2e-12, 3e-9, 10.)
    );
    document.source_text.clear();
    let assembled = assemble_document(&document).unwrap();
    let diode = device::<Diode>(&assembled.circuit, "D1");
    assert_eq!((diode.cjo, diode.tt, diode.rs), (2e-12, 3e-9, 10.));
}

#[test]
fn continued_waveforms_preserve_breakpoints_and_independent_drives() {
    let deck = "V1 in 0 DC 2\n+ PWL(0 0 1u 1\n+ 1u 4 2u 0)\n+ AC 3 45\n\
                I1 0 out SIN(1m 2m\n + 1k 10u\n+ 0 90)\n";
    let document = parse_netlist_document(deck).unwrap();
    assert_eq!(document.components.len(), 2);
    let ComponentPayload::IndependentSource { signal: v } = &document.components[0].payload else {
        panic!("expected a voltage source");
    };
    assert_eq!((v.dc_value, v.ac_magnitude, v.ac_phase), (2., 3., 45.));
    assert_eq!(
        v.waveform,
        Some(SourceWaveform::Pwl {
            points: vec![(0., 0.), (1e-6, 1.), (1e-6, 4.), (2e-6, 0.)],
        })
    );
    let ComponentPayload::IndependentSource { signal: i } = &document.components[1].payload else {
        panic!("expected a current source");
    };
    assert_eq!(
        i.waveform,
        Some(SourceWaveform::Sin {
            offset: 1e-3,
            amplitude: 2e-3,
            frequency: 1e3,
            delay: 10e-6,
            damping: 0.,
            phase_deg: 90.,
        })
    );
}

#[test]
fn measurements_use_continued_initial_conditions_and_transient_options() {
    let deck = "R1 out 0 1k\nC1 out 0 1u\n.IC V(out)=\n+ 750m\n\
                .tran 1u\n+ 10u 0\n+ 500n UIC\n\
                .meas tran start FIND\n+ V(out) ; AT=10u\n+ AT=0\n";
    let prepared = parse_prepared_netlist(deck).unwrap().without_source_text();
    let doc = prepared.document();
    assert_eq!(doc.initial_voltages, [("out".to_owned(), 0.75)]);
    assert_eq!(
        doc.analyses[0],
        AnalysisSpec::TransientUic {
            step: 1e-6,
            stop: 10e-6,
            start: 0.,
            max_step: Some(500e-9),
        }
    );
    let mut session = SimulationSession::from_prepared(prepared).unwrap();
    let RunOutput::Measurements { results, .. } = session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected a measurement");
    };
    assert_eq!(results.len(), 1);
    assert!((results[0].value - 0.75).abs() < 1e-9);
}

#[test]
fn prepared_parameter_steps_rebind_the_whole_continued_expression() {
    let deck = ".param r=\n+ 1k\nV1 in 0 10\nR1 in out {r\n+ * 2}\nR2 out 0 2k\n\
                .step param r 1k\n+ 3k 1k\n";
    let prepared = parse_prepared_netlist(deck).unwrap().without_source_text();
    let mut session = SimulationSession::from_prepared(prepared).unwrap();
    let out = session.circuit().get_node_index("out").unwrap() - 1;
    let RunOutput::ParameterSweep { result, .. } = session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected a parameter sweep");
    };
    assert_eq!(result.step_values, [1000., 2000., 3000.]);
    for (row, expected) in result.node_voltages.iter().zip([5., 10. / 3., 2.5]) {
        assert!((row[out] - expected).abs() < 1e-7);
    }
}

#[test]
fn hierarchical_ports_and_storage_initial_conditions_join_before_expansion() {
    let deck = "X1 a\n+ b cell\n.subckt cell p\n+ q\n\
                C1 p q 200p\n+ IC=\n+ -250m\nL1 q 0\n+ 2m\n+IC=3m\n.ends\n";
    let mut document = parse_netlist_document(deck).unwrap();
    assert_eq!(document.subcircuits[0].external_nodes, ["p", "q"]);
    assert_eq!(document.subcircuits[0].body.len(), 2);
    document.source_text.clear();
    let circuit = assemble_document(&document).unwrap().circuit;
    let c = device::<Capacitor>(&circuit, "X1.C1");
    let l = device::<Inductor>(&circuit, "X1.L1");
    assert_eq!((c.value, c.initial_voltage), (200e-12, Some(-0.25)));
    assert_eq!((l.value, l.initial_current), (2e-3, Some(3e-3)));
    assert_eq!(c.node_n, l.node_p);
    assert_eq!(circuit.node_name(l.node_p), Some("b"));
}

#[test]
fn legacy_flat_assembly_uses_the_same_continued_cards() {
    // The model-less diode forces the executable source fallback.
    let document = NetlistDocument::new(
        "V1 in 0 DC\n+ 3 AC 2\nR1 in out\n+ 1k\nC1 out 0 1n\n+ IC=0.25\nD1 out 0\n",
    );
    let circuit = assemble_document_with_source_fallback(&document)
        .unwrap()
        .circuit;
    assert_eq!(circuit.elements().len(), 4);
    let v = device::<VoltageSource>(&circuit, "V1");
    assert_eq!((v.value, v.ac_magnitude), (3., 2.));
    assert_eq!(
        device::<Capacitor>(&circuit, "C1").initial_voltage,
        Some(0.25)
    );
}

#[test]
fn leading_plus_inside_a_control_block_does_not_extend_a_netlist_or_print_card() {
    let parsed =
        parse_netlist_full("R1 a 0 1k\n.control\nprint v(a)\n+ v(b)\nrun\n.endc\nR2 b 0\n+ 2k\n")
            .unwrap();
    let control = parsed.control_block.unwrap();
    assert!(matches!(control.commands.as_slice(),
        [ControlCommand::Print(probe), ControlCommand::Run] if probe == "V(A)"
    ));
    assert_eq!(parsed.circuit.elements().len(), 2);
}

#[test]
fn orphan_and_empty_continuations_cannot_fall_back_to_an_incomplete_deck() {
    for deck in [
        "+ 1k\nR1 a 0 1k\n",
        "* comment\n \n ; comment\n  + stray\n",
        "R1 a 0 1k\n+\n",
        "R1 a 0 1k\n  +  ; empty comment\n",
        "R1 a 0 1k\n.control\nrun\n.endc\n+ 2k\n",
    ] {
        assert!(
            matches!(parse_netlist_document(deck), Err(SpicError::Parse(_))),
            "{deck}"
        );
        assert!(
            matches!(parse_prepared_netlist(deck), Err(SpicError::Parse(_))),
            "{deck}"
        );
    }
}
