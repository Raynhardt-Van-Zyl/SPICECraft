use num_complex::Complex64;
use spice_core::{
    analysis::{ACAnalysis, ACSweepMode},
    circuit::{elements::MutualInductor, Circuit},
    engine::SimulationSession,
    netlist::{
        assemble_document, assemble_document_with_source_fallback, ComponentPayload,
        NetlistDocument,
    },
    parser::{parse_netlist, parse_netlist_document, parse_prepared_netlist},
};

// Each winding has j1 ohm impedance at 1 Hz. The 1 ohm source resistance
// keeps the DC bias well posed when legacy replay adds a nonlinear load.
fn transformer(coupling: &str) -> String {
    format!(
        "K1 lP lS {coupling}\nV1 src 0 AC 1\nRin src in 1\nLp in 0 {{winding}} IC=0\n\
         LS out 0 {{winding}}\nRout out 0 1\n.param winding=0.15915494309189535 base=0.5"
    )
}

fn secondary(circuit: &Circuit) -> Complex64 {
    let response = ACAnalysis::new(1., 1., 1)
        .with_sweep_mode(ACSweepMode::Linear)
        .run(circuit)
        .unwrap();
    response[0].voltages[circuit.get_node_index("out").unwrap() - 1]
}

#[test]
fn full_forward_referenced_expression_survives_source_removal_and_legacy_replay() {
    let literal = secondary(&parse_netlist(&transformer("0.8")).unwrap());
    for expression in ["{0.5 + 0.3}", "'base + 300m'", "{base\n+ + 0.3}"] {
        let deck = transformer(expression);
        let prepared = parse_prepared_netlist(&deck).unwrap().without_source_text();
        let session = SimulationSession::from_prepared(prepared).unwrap();
        // A model-less diode exercises the legacy executable fallback.
        let source = NetlistDocument::new(format!("{deck}\nD1 x 0"));
        let replay = assemble_document_with_source_fallback(&source).unwrap();
        for circuit in [session.circuit(), &replay.circuit] {
            let actual = secondary(circuit);
            assert!((actual - literal).norm() < 1e-12, "{expression}: {actual}");
        }
    }
}

#[test]
fn signed_coupling_matches_the_loaded_secondary_including_both_limits() {
    for k in [-1., -0.8, 0., 0.8, 0.999999, 1.] {
        let actual = secondary(&parse_netlist(&transformer(&k.to_string())).unwrap());
        // 1 = (1+j) Ip + jk Is and 0 = jk Ip + (1+j) Is, with Vs = -Is.
        let expected = Complex64::new(0., k) / Complex64::new(k * k, 2.);
        assert!((actual - expected).norm() < 1e-10, "k={k}: {actual}");
    }
}

#[test]
fn bad_coupling_operands_do_not_default_to_zero_or_ignore_trailing_fields() {
    for operand in [
        "",
        "missing",
        "0.8 trailing",
        "0.8 0.2",
        "{1 / 0}",
        "{V(in)}",
        "{base + }",
        "1e309",
        "NaN",
        "-1.01",
        "1.01",
    ] {
        let deck = transformer(operand);
        let error = parse_netlist_document(&deck).unwrap_err().to_string();
        assert!(error.contains("K1"), "{operand}: {error}");
    }
    for card in ["K1 Lp", "Kpair Lp Ls", "Kpair Lp Ls missing"] {
        assert!(parse_netlist_document(card).is_err(), "{card}");
    }
}

#[test]
fn coupled_coils_must_be_distinct_unambiguous_positive_inductors() {
    for (devices, expected) in [
        ("L1 in 0 1m", "L2"),
        ("L1 in 0 1m\nL2 out 0 0", "L2"),
        ("L1 in 0 -1m\nL2 out 0 1m", "L1"),
        ("L1 in 0 1m\nl1 a 0 2m\nL2 out 0 1m", "L1"),
        ("L1 in 0 1m\nL2 out 0 1m\nK2 l2 l1 -0.3", "K2"),
    ] {
        let deck = format!("K1 L1 L2 0.8\n{devices}");
        let error = parse_netlist(&deck).err().unwrap().to_string();
        assert!(error.contains(expected), "{deck}: {error}");
        let source = NetlistDocument::new(format!("{deck}\nD1 x 0"));
        let error = assemble_document_with_source_fallback(&source)
            .err()
            .unwrap()
            .to_string();
        assert!(error.contains(expected), "{deck}: {error}");
    }
    for card in ["K1 L1 l1 0", "K1 L1 R1 0.8"] {
        let deck = format!("{card}\nL1 in 0 1m\nR1 out 0 100");
        let error = parse_netlist(&deck).err().unwrap().to_string();
        assert!(error.contains("K1"), "{card}: {error}");
    }
}

#[test]
fn distinct_pairs_can_share_a_winding_with_different_turns_ratios() {
    let circuit =
        parse_netlist("K1 L1 L2 0.5\nK2 l3 l1 -0.25\nL1 p 0 1m\nL2 s 0 4m\nL3 t 0 9m").unwrap();
    let values: Vec<_> = circuit
        .elements()
        .iter()
        .filter_map(|e| e.as_any().downcast_ref::<MutualInductor>())
        .map(|mutual| mutual.mutual_inductance.unwrap())
        .collect();
    assert_eq!(values.len(), 2);
    assert!((values[0] - 1e-3).abs() < 1e-16);
    assert!((values[1] + 0.75e-3).abs() < 1e-16);
}

#[test]
fn edited_payloads_cannot_bypass_validation_by_replaying_valid_source() {
    for value in [f64::NAN, f64::INFINITY, -1.2, 1.2] {
        let mut document = parse_netlist_document(&transformer("0.8")).unwrap();
        let ComponentPayload::MutualInductor { coupling, .. } = &mut document.components[0].payload
        else {
            panic!("expected K1")
        };
        *coupling = value;
        let error = assemble_document_with_source_fallback(&document)
            .err()
            .unwrap()
            .to_string();
        assert!(error.contains("K1"), "{error}");
    }
}

#[test]
fn geometric_mean_does_not_underflow_or_overflow_when_the_result_is_finite() {
    for value in [1e-200, 1e200] {
        let deck = format!("K1 L1 L2 -0.5\nL1 p 0 {value:e}\nL2 s 0 {value:e}");
        let document = parse_netlist_document(&deck).unwrap();
        let assembled = assemble_document(&document).unwrap();
        let mutual = assembled.circuit.elements()[0]
            .as_any()
            .downcast_ref::<MutualInductor>()
            .unwrap();
        assert!((mutual.mutual_inductance.unwrap() / value + 0.5).abs() < 1e-14);
    }
    // A nonzero k must never disappear when the final product underflows.
    let tiny = "K1 L1 L2 1e-200\nL1 p 0 1e-200\nL2 s 0 1e-200";
    let error = parse_netlist(tiny).err().unwrap().to_string();
    assert!(
        error.contains("K1") && error.contains("unrepresentable"),
        "{error}"
    );
}
