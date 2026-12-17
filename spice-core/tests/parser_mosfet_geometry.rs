use spice_core::{
    circuit::{elements::Mosfet, Circuit},
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    netlist::{
        assemble_document, assemble_document_with_source_fallback, ComponentPayload,
        NetlistDocument,
    },
    parser::{parse_netlist, parse_netlist_document, parse_prepared_netlist},
};

fn check_geometry(circuit: &Circuit, width: f64, length: f64, multiplier: f64) {
    let mos = circuit
        .elements()
        .iter()
        .find_map(|device| device.as_any().downcast_ref::<Mosfet>())
        .unwrap();
    assert!((mos.model.width - width).abs() < 1e-18);
    assert!((mos.model.length - length).abs() < 1e-18);
    assert_eq!(mos.model.multiplier, multiplier);
}

#[test]
fn geometry_expressions_match_in_typed_hierarchical_and_legacy_decks() {
    let card = "M1 d g 0 0 NM w = {max(factor * 2u, 1u)}, ; ignore L=8u M=5\n\
                + l = '6u / factor' m = {factor / 2}";
    let models = ".model NM NMOS(W=8u L=4u)\n.param factor=3";
    let flat = format!("{card}\n{models}\n");
    let mut typed = parse_netlist_document(&flat).unwrap();
    typed.source_text.clear();
    let prepared = parse_prepared_netlist(&flat).unwrap().without_source_text();
    let session = SimulationSession::from_prepared(prepared).unwrap();
    let legacy = NetlistDocument::new(format!("{flat}Dlegacy d 0\n"));
    let hierarchical = format!("X1 out in cell\n.subckt cell d g\n{card}\n.ends\n{models}");
    for circuit in [
        session.circuit(),
        &assemble_document(&typed).unwrap().circuit,
        &assemble_document_with_source_fallback(&legacy)
            .unwrap()
            .circuit,
        &parse_netlist(&hierarchical).unwrap(),
    ] {
        check_geometry(circuit, 6e-6, 2e-6, 1.5);
    }
}

#[test]
fn geometry_overrides_only_the_dimensions_given_on_the_instance() {
    for (options, multiplier) in [
        ("(W=8u w=4u)", 1.),
        ("OFF W=4u", 1.),
        ("W=4u OFF", 1.),
        ("AD=1p W=4u M=2", 2.),
        ("(M=2 W=4u m=0.5) OFF", 0.5),
    ] {
        let deck = format!("M1 d g s b NM {options}\n.model NM NMOS(W=12u L=3u)");
        check_geometry(&parse_netlist(&deck).unwrap(), 4e-6, 3e-6, multiplier);
    }
    let doc = parse_netlist_document("M1 d g s b NM AD=1p W=4u M=2").unwrap();
    let ComponentPayload::Mosfet { parameters, .. } = &doc.components[0].payload else {
        panic!("expected MOSFET parameters");
    };
    assert_eq!(parameters["AD"], 1e-12);
    assert_eq!(parameters["M"], 2.);
}

#[test]
fn grouped_dimensions_and_off_flags_keep_the_geometry_operands_intact() {
    for options in [
        "W=4u (L=3u)",
        "(W=4u) (L=3u)",
        "W=4u,OFF,L=3u",
        "W=1u + OFF L=OFF",
        "(W = max(1u, OFF) + 1u, L=(2u + 1u))",
    ] {
        let deck = format!(".param OFF=3u\nM1 d g s b NM {options}\n.model NM NMOS");
        check_geometry(&parse_netlist(&deck).unwrap(), 4e-6, 3e-6, 1.);
    }
}

#[test]
fn grouped_junction_geometry_retains_explicit_zero_and_final_assignments() {
    let document = parse_netlist_document(
        ".param scale=2\nM1 d g s b NM (AD=1p ad = 'scale * 3p', As={max(5p, scale * 2p)}\n\
         + pd = 0, Ps=(scale + 2) * 1u) OFF\nM2 d g s b NM\n",
    )
    .unwrap();
    let parameters = |index: usize| {
        let ComponentPayload::Mosfet { parameters, .. } = &document.components[index].payload
        else {
            panic!("expected MOSFET parameters");
        };
        parameters
    };
    let geometry = parameters(0);
    assert_eq!(geometry.len(), 4);
    assert_eq!(geometry["AD"], 6e-12);
    assert_eq!(geometry["AS"], 5e-12);
    assert_eq!(geometry["PD"], 0.);
    assert_eq!(geometry["PS"], 4e-6);
    assert!(parameters(1).is_empty());
}

#[test]
fn malformed_geometry_cannot_fall_back_to_model_defaults() {
    for options in [
        "W",
        "W =",
        "L 1u",
        "W = -1u",
        "L = 0",
        "w = {1 / 0}",
        "L = {unknown} L=1u",
        "W={V(g)}",
        "L={TIME}",
        "(W=2u",
        "W=2u (L=1u",
        "W=2u (L=)",
        "W=2u (L=1u))",
        "W=2u,OFF,L=0",
        "W=2u L=1e999",
        "M",
        "M=",
        "W=1u (M=0)",
        "m=-0.5",
        "M=1e999",
        "M={unknown} M=2",
        "M={V(g)}",
        "M={TIME}",
        "M={1 / 0}",
        "AD=-1p",
        "AS=1p (PD=-1u)",
        "PS=-1u",
        "AS=-1p AS=0",
        "AD",
        "AS=",
        "pd={unknown}",
        "PS={TIME}",
        "Ad={V(d)}",
        "as={1 / 0}",
        "ps=1e999",
    ] {
        let card = format!("Mbad d g 0 0 NM {options}");
        let flat = format!("{card}\n.model NM NMOS(W=1u L=1u)");
        let typed = parse_netlist_document(&flat).unwrap_err();
        assert!(typed.to_string().contains("Mbad"), "{options}: {typed}");
        let legacy = NetlistDocument::new(format!("{flat}\nDlegacy d 0"));
        assert!(
            assemble_document_with_source_fallback(&legacy).is_err(),
            "{options}"
        );
        let hierarchical = format!("X1 d g cell\n.subckt cell d g\n{card}\n.ends");
        let Err(error) = parse_netlist(&hierarchical) else {
            panic!("accepted {options}");
        };
        assert!(error.to_string().contains("X1.Mbad"), "{options}: {error}");
    }
}

#[test]
fn a_control_local_model_cannot_enable_a_parameter_sweep() {
    let deck = ".param size=2\nM1 d g 0 0 NM L=1u\n.control\n\
                .model NM NMOS(W={size * 1u})\n.endc\n.step param size 1 3 1";
    let mut session = SimulationSession::from_netlist(deck).unwrap();
    check_geometry(session.circuit(), 2e-6, 1e-6, 1.);
    let err = session.run(AnalysisRequest::Infer).unwrap_err().to_string();
    assert!(err.contains(".MODEL") && err.contains(".CONTROL"), "{err}");
}

fn geometry_sweep(options: &str, steps: &str) -> SimulationSession {
    let deck = format!(
        ".param copies=1\nVdd rail 0 6\nVg gate 0 2\nRload rail out 1k\n\
         M1 out gate 0 0 NM {options}\n.model NM NMOS(LEVEL=1 VTO=1 KP=400u W=1u L=1u LAMBDA=0)\n\
         .step param copies list {steps}\n"
    );
    let prepared = parse_prepared_netlist(&deck).unwrap().without_source_text();
    SimulationSession::from_prepared(prepared).unwrap()
}

#[test]
fn prepared_sweep_rebinds_the_final_multiplier_and_dimensions_together() {
    for (options, ratios) in [
        ("M={copies}", [3., 0.5, 2.]),
        (
            "(M=5 W={copies * 1u}, L='1u * (1 + copies)' m = {copies})",
            [9. / 4., 0.25 / 1.5, 4. / 3.],
        ),
    ] {
        let mut session = geometry_sweep(options, "3 0.5 2");
        let out = session.circuit().get_node_index("out").unwrap() - 1;
        let RunOutput::ParameterSweep { result, .. } = session.run(AnalysisRequest::Infer).unwrap()
        else {
            panic!("expected a parameter sweep");
        };
        assert_eq!(result.step_values, [3., 0.5, 2.]);
        assert_eq!(result.node_voltages.len(), ratios.len());
        for (row, ratio) in result.node_voltages.iter().zip(ratios) {
            // Vgs - Vto = 1 V, so Id = 200 uA * M * W / L in saturation.
            let expected = (6. - 0.2 * ratio) / (1. + 1e3 * 1e-12);
            assert!((row[out] - expected).abs() < 1e-8, "{options}: {row:?}");
        }
    }
}

#[test]
fn shadowed_or_invalid_multipliers_do_not_produce_sweep_results() {
    let mut session = geometry_sweep("M={copies} m=2", "1 2");
    check_geometry(session.circuit(), 1e-6, 1e-6, 2.);
    let error = session.run(AnalysisRequest::Infer).unwrap_err().to_string();
    assert!(error.contains("not used"), "{error}");

    for options in ["M={copies}", "M='1 / copies'"] {
        let mut session = geometry_sweep(options, "2 0");
        let error = session.run(AnalysisRequest::Infer).unwrap_err().to_string();
        assert!(error.contains("M1") && error.contains("M must"), "{error}");
        check_geometry(session.circuit(), 1e-6, 1e-6, 1.);
    }
}

#[test]
fn junction_geometry_replays_zero_and_rejects_invalid_late_samples() {
    for (key, unit) in [("AD", "1p"), ("AS", "1p"), ("PD", "1u"), ("PS", "1u")] {
        // The nominal value is zero, so dropping explicit zero would also
        // lose the only dependency on the stepped parameter.
        let option = format!("({key} = {{(copies - 1) * {unit}}})");
        let mut valid = geometry_sweep(&option, "2 1 3");
        let RunOutput::ParameterSweep { result, .. } = valid.run(AnalysisRequest::Infer).unwrap()
        else {
            panic!("expected a parameter sweep for {option}");
        };
        assert_eq!(result.step_values, [2., 1., 3.]);
        for invalid in [option, format!("{key} = '{unit} / copies'")] {
            let mut session = geometry_sweep(&invalid, "2 0");
            let error = session.run(AnalysisRequest::Infer).unwrap_err().to_string();
            assert!(
                error.contains("M1") && error.contains(&format!("{key} must")),
                "{invalid}: {error}"
            );
        }
    }
    let mut session = geometry_sweep("ad={copies * 1p} AD=0", "1 2");
    let error = session.run(AnalysisRequest::Infer).unwrap_err().to_string();
    assert!(error.contains("not used"), "{error}");
}
