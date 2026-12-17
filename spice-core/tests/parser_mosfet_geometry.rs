use spice_core::{
    circuit::{elements::Mosfet, Circuit},
    engine::{AnalysisRequest, SimulationSession},
    netlist::{
        assemble_document, assemble_document_with_source_fallback, ComponentPayload,
        NetlistDocument,
    },
    parser::{parse_netlist, parse_netlist_document, parse_prepared_netlist},
};

fn check_geometry(circuit: &Circuit, width: f64, length: f64) {
    let mos = circuit
        .elements()
        .iter()
        .find_map(|device| device.as_any().downcast_ref::<Mosfet>())
        .unwrap();
    assert!((mos.model.width - width).abs() < 1e-18);
    assert!((mos.model.length - length).abs() < 1e-18);
}

#[test]
fn geometry_expressions_match_in_typed_hierarchical_and_legacy_decks() {
    let card = "M1 d g 0 0 NM w = {max(factor * 2u, 1u)}, ; ignore L=8u\n+ l = '6u / factor'";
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
        check_geometry(circuit, 6e-6, 2e-6);
    }
}

#[test]
fn geometry_overrides_only_the_dimensions_given_on_the_instance() {
    for options in ["(W=8u w=4u)", "OFF W=4u", "W=4u OFF", "AD=1p W=4u M=2"] {
        let deck = format!("M1 d g s b NM {options}\n.model NM NMOS(W=12u L=3u)");
        check_geometry(&parse_netlist(&deck).unwrap(), 4e-6, 3e-6);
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
        check_geometry(&parse_netlist(&deck).unwrap(), 4e-6, 3e-6);
    }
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
    check_geometry(session.circuit(), 2e-6, 1e-6);
    let err = session.run(AnalysisRequest::Infer).unwrap_err().to_string();
    assert!(err.contains(".MODEL") && err.contains(".CONTROL"), "{err}");
}
