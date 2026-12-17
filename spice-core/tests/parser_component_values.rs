use spice_core::{
    circuit::elements::{CCCS, CCVS, VCCS, VCVS},
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    netlist::{
        assemble_document, assemble_document_with_source_fallback, ComponentPayload,
        NetlistDocument,
    },
    parser::{parse_netlist, parse_netlist_document, parse_prepared_netlist},
    SpicError,
};

#[test]
fn malformed_values_cannot_become_zero_or_a_trailing_token() {
    for prefix in [
        "R1 x 0",
        "C1 x 0",
        "L1 x 0",
        "E1 x 0 in 0",
        "G1 x 0 in 0",
        "F1 x 0 V1",
        "H1 x 0 V1",
    ] {
        let name = prefix.split_whitespace().next().unwrap();
        for operand in [
            "unknown",
            "{missing}",
            "unknown 2k",
            "1k garbage",
            "2.3.4",
            "1e+",
            "1e999",
            "{1e-999}",
            "1e-999 3",
            "NaN",
            "-inf",
            "1k+",
            "{1 + 2",
            "'2 * 3",
            "1/0",
            "sqrt(-1)",
            "TIME",
            "{V(in)}",
            "I(V1)",
            "if(1,1,missing)",
        ] {
            let deck = format!("{prefix} {operand}\nV1 in 0 1\n");
            for result in [
                parse_netlist_document(&deck).map(|_| ()),
                SimulationSession::from_netlist(&deck).map(|_| ()),
            ] {
                assert!(
                    matches!(result, Err(SpicError::Parse(message)) if message.contains(name)),
                    "{deck}"
                );
            }
            // The model-less diode usually allows the legacy parser to run.
            let source = NetlistDocument::new(format!("D1 in 0\n{deck}"));
            assert!(
                matches!(
                    assemble_document_with_source_fallback(&source),
                    Err(SpicError::Circuit(message)) if message.contains(name)
                ),
                "{deck}"
            );
        }
    }
    for operand in ["0 1k garbage", "0 1k 2k", "{zero} 1k"] {
        let deck = format!(".PARAM zero=0\nR1 x 0 {operand}\n");
        assert!(parse_netlist_document(&deck).is_err(), "{deck}");
    }
}

#[test]
fn valid_signed_spaced_and_scaled_operands_match_legacy_execution() {
    let deck = "R1 x 0 0 {scale * 1kOhm}\nC1 y 0 0\nL1 z 0 913uH\n\
                E1 e 0 in 0 '-scale * 2'\nG1 g 0 in 0 0\nF1 f 0 V1 {1 - scale}\n\
                H1 h 0 V1 1k + 2k ; ignored\nV1 in 0 1\n.PARAM scale = 2\n";
    let legacy = NetlistDocument::new(format!("{deck}D1 in 0\n"));
    let arithmetic = parse_netlist("R1 x 0 0 - 2 ^ 2 + 5").unwrap();
    assert_eq!(arithmetic.elements()[0].get_value(), 1.);
    for circuit in [
        parse_netlist(deck).unwrap(),
        assemble_document_with_source_fallback(&legacy)
            .unwrap()
            .circuit,
    ] {
        let e = circuit.elements();
        assert_eq!(e[0].get_value(), 2000.);
        assert_eq!(e[1].get_value(), 0.);
        assert_eq!(e[2].get_value(), 913e-6);
        assert_eq!(e[3].as_any().downcast_ref::<VCVS>().unwrap().gain, -4.);
        assert_eq!(
            e[4].as_any()
                .downcast_ref::<VCCS>()
                .unwrap()
                .transconductance,
            0.
        );
        assert_eq!(
            e[5].as_any().downcast_ref::<CCCS>().unwrap().current_gain,
            -1.
        );
        assert_eq!(
            e[6].as_any()
                .downcast_ref::<CCVS>()
                .unwrap()
                .transresistance,
            3000.
        );
    }
}

#[test]
fn nested_subcircuits_report_the_scoped_element_even_on_mixed_decks() {
    for designator in ['R', 'C', 'L'] {
        for extra in ["", "D1 in 0", "Z1 in 0 1", "Rbad in 0"] {
            let deck = format!(
                ".TITLE Missing global\nV1 in 0 1\n{extra}\nX1 in Shell\n\
                 .SUBCKT Shell p\nX2 p Load\n.ENDS\n.SUBCKT Load p\n\
                 {designator}bad p 0 {{unknown + 1}}\n.ENDS\n"
            );
            let doc = parse_netlist_document(&deck).unwrap();
            let scoped = format!("X1.X2.{designator}bad");
            for result in [
                assemble_document(&doc),
                assemble_document_with_source_fallback(&doc),
                assemble_document_with_source_fallback(&NetlistDocument::new(deck)),
            ] {
                assert!(
                    matches!(
                        result, Err(SpicError::Circuit(message))
                            if message.contains(&scoped) && message.contains("UNKNOWN")
                    ),
                    "{scoped} with {extra}"
                );
            }
        }
    }
    let valid = ".PARAM R = 1k\nX1 in Load\n.SUBCKT Load p\nR1 p 0 0 { R * 2 }\n.ENDS\n";
    assert_eq!(
        parse_netlist(valid).unwrap().elements()[0].get_value(),
        2000.
    );
}

#[test]
fn parameter_sweeps_bind_the_same_spaced_operand_without_source_text() {
    let deck = ".param SCALE = 1, BASE = 'MAX(1k, 2k) / 2' ; ignored BASE=3\n\
                V1 in 0 10\nR1 in out 0 { BASE * SCALE }\nR2 out 0 'BASE'\n\
                .STEP PARAM SCALE 1 3 1\n";
    let prepared = parse_prepared_netlist(deck).unwrap().without_source_text();
    let mut session = SimulationSession::from_prepared(prepared).unwrap();
    let RunOutput::ParameterSweep { nodes, result, .. } =
        session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected a parameter sweep");
    };
    let out = nodes.iter().position(|name| name == "out").unwrap();
    assert_eq!(result.step_values, [1., 2., 3.]);
    for (sample, expected) in result.node_voltages.iter().zip([5., 10. / 3., 2.5]) {
        assert!((sample[out] - expected).abs() < 1e-7);
    }
}

#[test]
fn malformed_global_assignments_cannot_supply_partial_values() {
    for operand in [
        "1k)junk",
        "2e+",
        "1 2",
        "{1 + }",
        "{missing}",
        "{1e-999 + 1}",
        "V(in)",
        "TIME",
    ] {
        let deck = format!(".PARAM P={operand}\nR1 x 0 {{P}}\n.STEP PARAM P 1 3 1\n");
        assert!(
            matches!(
                parse_prepared_netlist(&deck),
                Err(SpicError::Parse(message)) if message.contains(".PARAM P")
            ),
            "{deck}"
        );
    }
}

#[test]
fn invalid_typed_values_cannot_use_valid_source_text_as_a_backup() {
    for (card, edited) in [
        ("R1 out 0 1k", f64::NAN),
        ("E1 out 0 in 0 2", f64::INFINITY),
    ] {
        let mut doc = parse_netlist_document(&format!("V1 in 0 1\n{card}\nD1 in 0\n")).unwrap();
        let component = &mut doc.components[1];
        match &mut component.payload {
            ComponentPayload::Passive { value }
            | ComponentPayload::ControlledSource { gain: value, .. } => *value = edited,
            _ => panic!("unexpected component"),
        }
        let name = component.name.clone();
        assert!(matches!(
            assemble_document_with_source_fallback(&doc),
            Err(SpicError::Circuit(message)) if message.contains(&name) && message.contains("finite")
        ));
    }
}
