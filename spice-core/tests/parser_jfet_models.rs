use spice_core::{
    analysis::DCAnalysis,
    circuit::{
        elements::{
            JFETPolarity::{NChannel, PChannel},
            JFET, VT,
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
             TNOM=27 XTI=0 EG=1.11 KF=0 AF=1 NLEV=2 GDSNOI=1",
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
        assert_eq!((model.tnom, model.temperature_c), (27., 27.));
        assert_eq!((model.n, model.eg), (1., 1.11));
        assert_eq!(model.xti, 0.);
        assert_eq!((model.tcv, model.bex), (0., 0.));
        assert_eq!((model.vtotc, model.betatce), (None, None));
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
        "CGD=-1p",
        "CGS=-1p",
        "FC=1",
        "FC=-.1",
        "B=.9",
        "TNOM=-273.15",
        "TNOM=-274",
        "N=0",
        "N=-1",
        "EG=-0.1",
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
fn invalid_models_and_instance_options_never_fall_back_to_defaults() {
    for tail in [
        "unknown",
        "missing 1",
        "njf\n.model NJF NMOS",
        "x\n.model x D",
        "PJF -2",
        "PJF 0",
        "PJF 1 2",
        "PJF AREA = {missing + 2}",
        "PJF M =",
        "PJF M=0",
        "PJF M=-1",
        "PJF M=1e309",
        "PJF M=1e200 AREA=1e200",
        "PJF M=1e-200 AREA=1e-200",
        "huge 1e10\n.model huge PJF BETA=1e300",
        "large 1e10\n.model large PJF IS=1e300",
        "tiny 1e-50\n.model tiny PJF IS=1e-300",
        "NJF AREA=0",
        "JFET MULT=2",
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
    for key in [
        "VTO", "TNOM", "N", "XTI", "EG", "TCV", "VTOTC", "BEX", "BETATCE",
    ] {
        doc.models[0].parameters.insert(key.into(), f64::NAN);
        assert!(matches!(
            assemble_document_with_source_fallback(&doc),
            Err(SpicError::Circuit(message)) if message.contains(key) && message.contains("J1")
        ));
        doc.models[0].parameters.remove(key);
    }
}

#[test]
fn temperature_coefficients_survive_typed_and_legacy_assembly_and_instance_scaling() {
    let deck = "Jp d g 0 warm 2 M=3\nJn d g 0 cool\n\
                .model warm PJF (tnom={t + 5} n=2 eg=0 xti=-1.25 tcv=2m bex=-1.5 vtotc=0 betatce=0)\n\
                .model cool NJF (TNOM=0 N=0.75 EG=.9 XTI=3 VTOTC=-500u BETATCE=.1)\n\
                .param t=30\n";
    let mut doc = parse_netlist_document(deck).unwrap();
    doc.source_text.clear();
    let legacy = NetlistDocument::new(format!("{deck}D1 d 0\n"));
    for circuit in [
        assemble_document(&doc).unwrap().circuit,
        assemble_document_with_source_fallback(&legacy)
            .unwrap()
            .circuit,
    ] {
        let p = &jfet(&circuit, "Jp").model;
        assert_eq!((p.tnom, p.temperature_c), (35., 27.));
        assert_eq!((p.n, p.eg, p.xti), (2., 0., -1.25));
        assert_eq!((p.tcv, p.bex), (2e-3, -1.5));
        assert_eq!((p.vtotc, p.betatce), (Some(0.), Some(0.)));
        assert_eq!((p.beta, p.is), (6. * 1e-4, 6. * 1e-14));
        let n = &jfet(&circuit, "Jn").model;
        assert_eq!((n.tnom, n.temperature_c), (0., 27.));
        assert_eq!((n.n, n.eg, n.xti), (0.75, 0.9, 3.));
        assert_eq!((n.tcv, n.bex), (0., 0.));
        assert_eq!((n.vtotc, n.betatce), (Some(-0.0005), Some(0.1)));
    }
}

#[test]
fn temperature_validation_uses_the_effective_instance_beta() {
    // Each multiplier is finite on its own. Applying BEX at 27 °C to the
    // larger instance makes its effective channel coefficient overflow.
    let deck = "X1 d g Cell\n.subckt Cell d g\nJ1 d g 0 hot AREA=1\n.ends\n\
                .model hot NJF BETA=1e300 TNOM=0 BEX=150\n";
    parse_netlist(deck).unwrap();
    let scaled = deck.replace("AREA=1", "AREA=1e4");
    assert!(matches!(
        parse_netlist(&scaled),
        Err(SpicError::Circuit(message))
            if message.contains("temperature") && message.contains("X1.J1")
    ));
}

#[test]
fn positional_and_named_scaling_agree_for_typed_and_legacy_instances() {
    let deck = "J1 a g 0 chip {x + 1} M = {2 * x}\n\
                J2 b g 0 chip m=4, area = 3\n\
                J3 c g 0 chip AREA=500m M=.25\n\
                J4 d g 0 chip\n\
                J5 e g 0 0 NJFET 2\n\
                .param x=2\n.model chip PJF (VTO=-3 BETA=250u IS=1p LAMBDA=.02 PB=.75 CGS=5p CGD=1p FC=.3)\n";
    let mut doc = parse_netlist_document(deck).unwrap();
    doc.source_text.clear();
    assert_eq!(
        doc.components[0].payload,
        ComponentPayload::ScaledJfet {
            model: "CHIP".to_owned(),
            area: 3.0,
            multiplier: 4.0,
        }
    );
    for component in &mut doc.components {
        component.raw_fields.clear();
        component.source_line.clear();
    }
    let legacy = NetlistDocument::new(format!("{deck}D1 a 0\n"));
    for circuit in [
        assemble_document(&doc).unwrap().circuit,
        assemble_document_with_source_fallback(&legacy)
            .unwrap()
            .circuit,
    ] {
        for (name, scale) in [("J1", 12.), ("J2", 12.), ("J3", 0.125), ("J4", 1.)] {
            let model = &jfet(&circuit, name).model;
            assert_eq!(model.polarity, PChannel);
            assert_eq!(model.beta, 250e-6 * scale);
            assert_eq!(model.is, 1e-12 * scale);
            assert_eq!(model.vto, -3.);
            assert_eq!(model.lambda, 0.02);
            assert_eq!(model.pb, 0.75);
            assert_eq!(model.fc, 0.3);
            assert_eq!(model.cgs, 5e-12 * scale);
            assert_eq!(model.cgd, 1e-12 * scale);
        }
        let generic = &jfet(&circuit, "J5").model;
        assert_eq!(generic.polarity, NChannel);
        assert_eq!(generic.beta, 2e-4);
        assert_eq!(generic.is, 2e-14);
    }
}

#[test]
fn typed_scale_validation_takes_priority_over_original_source() {
    let mut doc = parse_netlist_document("J1 d g 0 NJF 2 M=3\n").unwrap();
    for (area, multiplier) in [
        (-1., -1.),
        (0., 1.),
        (1., f64::NAN),
        (f64::INFINITY, 1.),
        (f64::MAX, 2.),
    ] {
        doc.components[0].payload = ComponentPayload::ScaledJfet {
            model: "NJF".into(),
            area,
            multiplier,
        };
        assert!(matches!(
            assemble_document_with_source_fallback(&doc),
            Err(SpicError::Circuit(message)) if message.contains("J1") && message.contains("AREA")
        ));
    }
}

#[test]
fn nested_scaled_instances_bind_global_parameters_without_altering_the_model() {
    let deck = "Xa a g Cell\nXb b g Cell\n\
                .subckt Cell d g\nJ1 d g 0 foo AREA = {x + 1} M={x}\nJ2 d g 0 foo\n.ends\n\
                .param x=2\n.model foo NJF IS=0 BETA=1m\n";
    let circuit = parse_netlist(deck).unwrap();
    for path in ["Xa", "Xb"] {
        for (name, beta) in [("J1", 6e-3), ("J2", 1e-3)] {
            let model = &jfet(&circuit, &format!("{path}.{name}")).model;
            assert_eq!(model.beta, beta);
            assert_eq!(model.is, 0.);
        }
    }
    for invalid in ["{x - 2}", "{missing}", "1e309"] {
        let deck = deck.replace("{x + 1}", invalid);
        let Err(error) = parse_netlist(&deck) else {
            panic!("unexpected success for {deck}");
        };
        assert!(error.to_string().contains("Xa.J1"), "{error}");
    }
}

#[test]
fn dc_current_scales_once_in_the_channel_and_both_gate_junctions() {
    let circuit = parse_netlist(
        "Vdd rail 0 5\nVg gate 0 -1\nRd rail out 1k\nJ1 out gate 0 NJF 2 M=3\n\
         Ig 0 bias 1m\nJ2 0 bias 0 NJF M=2 AREA=3\n",
    )
    .unwrap();
    let dc = DCAnalysis::new().run(&circuit).unwrap();
    // In saturation Vgs - Vto = 1 V. The six identical channels each
    // conduct 100 µA. The driven gate feeds two equal junctions per device.
    let drain = jfet(&circuit, "J1").node_d;
    let gate = jfet(&circuit, "J2").node_g;
    let bias = VT * (1e-3_f64 / (2. * 6. * 1e-14)).ln_1p();
    assert!((dc[drain - 1] - 4.4).abs() < 1e-6, "{dc:?}");
    assert!((dc[gate - 1] - bias).abs() < 1e-6, "{dc:?}");
}
