use spice_core::{
    circuit::{
        elements::{
            JFETPolarity::{NChannel, PChannel},
            JFET,
        },
        Circuit,
    },
    netlist::{
        assemble_document, assemble_document_with_source_fallback, ComponentPayload,
        NetlistDocument,
    },
    parser::{parse_netlist, parse_netlist_document},
    SpicError,
};

fn jfet<'a>(circuit: &'a Circuit, name: &str) -> &'a JFET {
    circuit
        .elements()
        .iter()
        .find(|device| device.get_name() == name)
        .unwrap()
        .as_any()
        .downcast_ref()
        .unwrap()
}

#[test]
fn model_lookup_follows_three_pins_in_typed_and_legacy_decks() {
    let deck = "J1 drain gate source pModel 1 M=1\nJ2 source gate 0 nModel AREA=1\n\
                .MODEL pModel PJF (LEVEL=1, VTO=-2.5, BETA={scale * 100u}, LAMBDA=.02, IS=2p, PB=.8)\n\
                .MODEL nModel njf VT0=-1.5 BETA=3m IS=0\n.PARAM scale=2\n";
    let mut doc = parse_netlist_document(deck).unwrap();
    doc.source_text.clear();
    assert!(matches!(&doc.components[0].payload,
        ComponentPayload::Jfet { model: Some(name) } if name == "PMODEL"));
    // A model-less diode also exercises the flat legacy assembler.
    let legacy = NetlistDocument::new(format!("{deck}D1 drain 0\n"));
    for circuit in [
        assemble_document(&doc).unwrap().circuit,
        assemble_document_with_source_fallback(&legacy)
            .unwrap()
            .circuit,
    ] {
        let p = jfet(&circuit, "J1");
        assert_eq!(circuit.node_name(p.node_d), Some("drain"));
        assert_eq!(circuit.node_name(p.node_g), Some("gate"));
        assert_eq!(circuit.node_name(p.node_s), Some("source"));
        assert_eq!(p.model.polarity, PChannel);
        assert_eq!(p.model.vto, -2.5);
        assert_eq!(p.model.beta, 200e-6);
        assert_eq!(p.model.lambda, 0.02);
        assert_eq!(p.model.is, 2e-12);
        assert_eq!(p.model.pb, 0.8);
        let n = jfet(&circuit, "J2");
        assert_eq!(n.model.polarity, NChannel);
        assert_eq!(n.model.vto, -1.5);
        assert_eq!(n.model.beta, 3e-3);
        assert_eq!(n.model.is, 0.);
    }
}

#[test]
fn default_and_legacy_forms_preserve_polarity_and_explicit_declarations_take_priority() {
    for (tail, polarity) in [
        ("", NChannel),
        ("NJF", NChannel),
        ("PJF", PChannel),
        ("0 NJFET", NChannel),
        ("PJFET", PChannel),
        ("JFET", NChannel),
        (
            "declared\n.MODEL declared NJF LEVEL=1 RD=0 RS=0 CGD=0 CGS=0 B=1 N=1 FC=.5 \
             TNOM=27 XTI=3 EG=1.11 KF=0 AF=1 NLEV=2 GDSNOI=1",
            NChannel,
        ),
    ] {
        let circuit = parse_netlist(&format!("J1 d g 0 {tail}\n")).unwrap();
        let model = &jfet(&circuit, "J1").model;
        assert_eq!(model.polarity, polarity);
        assert_eq!(model.vto, -2.);
        assert_eq!(model.beta, 1e-4);
        assert_eq!(model.lambda, 0.);
        assert_eq!(model.is, 1e-14);
        assert_eq!(model.pb, 1.);
        assert_eq!((model.rd, model.rs, model.cgd, model.cgs), (0., 0., 0., 0.));
    }
    let circuit = parse_netlist("Jinv d g 0 NJF\n.model njf PJFET beta=5m vto=-3\n").unwrap();
    let model = &jfet(&circuit, "Jinv").model;
    assert_eq!(model.polarity, PChannel);
    assert_eq!(model.vto, -3.);
    assert_eq!(model.beta, 5e-3);
}

#[test]
fn nested_jfets_use_global_models_and_instance_scoped_pin_bindings() {
    let deck =
        "Xpair a b gate Pair\n.SUBCKT Pair a b gate\nXa a gate Cell\nXb b gate Cell\n.ENDS\n\
                .SUBCKT Cell terminal ctrl\nJp terminal ctrl local device\nJn local ctrl 0\n.ENDS\n\
                .MODEL device PJF (IS=0, BETA=400u, LAMBDA=0.2, VTO=-3)\n";
    let mut doc = parse_netlist_document(deck).unwrap();
    doc.source_text.clear();
    let circuit = assemble_document(&doc).unwrap().circuit;
    for (instance, pin) in [("Xa", "a"), ("Xb", "b")] {
        let prefix = format!("Xpair.{instance}");
        let p = jfet(&circuit, &format!("{prefix}.Jp"));
        let n = jfet(&circuit, &format!("{prefix}.Jn"));
        assert_eq!(circuit.node_name(p.node_d), Some(pin));
        assert_eq!(circuit.node_name(p.node_g), Some("gate"));
        assert_eq!(
            circuit.node_name(p.node_s).unwrap(),
            format!("{prefix}.local")
        );
        assert_eq!(p.node_s, n.node_d);
        assert_eq!(p.model.polarity, PChannel);
        assert_eq!(p.model.beta, 4e-4);
        assert_eq!(p.model.lambda, 0.2);
        assert_eq!(p.model.vto, -3.);
        assert_eq!(n.model.polarity, NChannel);
        assert_eq!(n.node_s, 0);
    }
}

#[test]
fn invalid_models_identify_the_scoped_device_and_parameter() {
    for term in [
        "LEVEL=2",
        "IS=-1p",
        "BETA=0",
        "BETA=-2",
        "LAMBDA=-1m",
        "PB=0",
        "PB=-1",
        "RD=1",
        "RS=1",
        "CGD=1p",
        "CGS=1p",
        "B=.9",
        "TNOM=35",
        "N=2",
        "AF=2",
        "BETA2=2m",
    ] {
        let model = format!(".model bad NJF ({term})\n");
        let flat = format!("J1 d g 0 bad\nD1 d 0\n{model}");
        let nested = format!("X1 d g Cell\n.subckt Cell d g\nJ1 d g 0 bad\n.ends\n{model}");
        for (deck, name) in [(flat, "J1"), (nested, "X1.J1")] {
            let doc = parse_netlist_document(&deck).unwrap();
            for result in [
                assemble_document(&doc),
                assemble_document_with_source_fallback(&NetlistDocument::new(deck)),
            ] {
                let Err(SpicError::Circuit(message)) = result else {
                    panic!("expected a model error for {name}: {term}");
                };
                assert!(
                    message.contains(name)
                        && message.contains("bad")
                        && message.contains(term.split_once('=').unwrap().0),
                    "{term}: {message}"
                );
            }
        }
    }
}

#[test]
fn missing_and_wrong_models_and_unsupported_instance_scaling_never_fall_back_to_defaults() {
    for tail in [
        "unknown",
        "missing 1",
        "njf\n.model NJF NMOS",
        "x\n.model x D",
        "PJF 2",
        "NJF AREA=0",
        "JFET M=2",
        "PJF 1 AREA=1",
        "PJF m=1 m=1",
        "NJF OFF",
        "NJF IC=0",
        "BETA=1m",
    ] {
        let deck = format!("J1 d g 0 {tail}\n");
        let Err(error) = parse_netlist(&deck) else {
            panic!("unexpected success for {deck}");
        };
        assert!(error.to_string().contains("J1"), "{error}");
        assert!(assemble_document_with_source_fallback(&NetlistDocument::new(deck)).is_err());
    }

    let mut doc = parse_netlist_document("J1 d g 0 OK\n.MODEL OK NJF\n").unwrap();
    doc.models[0].parameters.insert("VTO".into(), f64::NAN);
    assert!(matches!(
        assemble_document_with_source_fallback(&doc),
        Err(SpicError::Circuit(message)) if message.contains("VTO") && message.contains("J1")
    ));
}
