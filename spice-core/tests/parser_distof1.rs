use spice_core::{
    analysis::{ACAnalysis, DCAnalysis, ParamSweepAnalysis},
    circuit::{
        elements::{CurrentSource, VoltageSource},
        Circuit,
    },
    netlist::{
        assemble_document, assemble_document_with_source_fallback, ComponentPayload,
        NetlistDocument,
    },
    parser::{parse_netlist, parse_netlist_document, parse_prepared_netlist},
    SpicError,
};

fn source<'a, T: 'static>(circuit: &'a Circuit, name: &str) -> &'a T {
    circuit
        .elements()
        .iter()
        .find(|element| element.get_name() == name)
        .unwrap()
        .as_any()
        .downcast_ref()
        .unwrap()
}

#[test]
fn typed_and_flat_legacy_sources_preserve_independent_excitations() {
    let deck = "Vdrive in ref dIsToF1 {amp * 2} 'angle - 90' AC 4 DC 3 PWL(0 5 1m 6)\n\
                Idrive ref out 4m AC 2m 40 DISTOF1 amp SIN(1m 3m 1k)\n\
                .param amp=250u angle=60\n";
    let mut document = parse_netlist_document(deck).unwrap();
    document.source_text.clear();
    for component in &mut document.components {
        component.raw_fields.clear();
        component.source_line.clear();
    }
    // A model-less diode exercises the legacy flat assembler.
    let legacy = NetlistDocument::new(format!("{deck}D1 ref 0\n"));
    for circuit in [
        assemble_document(&document).unwrap().circuit,
        assemble_document_with_source_fallback(&legacy)
            .unwrap()
            .circuit,
    ] {
        let v = source::<VoltageSource>(&circuit, "Vdrive");
        assert_eq!(v.disto_f1, Some((500e-6, -30.)));
        assert_eq!((v.value, v.ac_magnitude, v.ac_phase), (3., 4., 0.));
        assert_eq!(v.waveform.as_ref().unwrap().value_at(1e-3), 6.);
        let i = source::<CurrentSource>(&circuit, "Idrive");
        assert_eq!(i.disto_f1, Some((250e-6, 0.)));
        assert_eq!((i.value, i.ac_magnitude, i.ac_phase), (4e-3, 2e-3, 40.));
        assert_eq!(i.waveform.as_ref().unwrap().value_at(0.), 1e-3);
    }
}

#[test]
fn nested_instances_preserve_explicit_zero_and_signed_amplitudes() {
    let deck = "X1 a Block\nX2 b Block\n.subckt Block pin\nXcell pin Bias\n.ends\n\
                .subckt Bias node\nVbias node local AC 2 DISTOF1 0 30\n\
                Ibias 0 local PULSE(2m 3m) DISTOF1 {-peak} {phase + 30}\n.ends\n\
                .param peak=913u phase=15\n";
    let circuit = parse_netlist(deck).unwrap();
    for prefix in ["X1.Xcell", "X2.Xcell"] {
        let v = source::<VoltageSource>(&circuit, &format!("{prefix}.Vbias"));
        let i = source::<CurrentSource>(&circuit, &format!("{prefix}.Ibias"));
        assert_eq!(v.disto_f1, Some((0., 30.)));
        assert_eq!((v.ac_magnitude, v.ac_phase), (2., 0.));
        assert_eq!(i.disto_f1, Some((-913e-6, 45.)));
        assert_eq!((i.ac_magnitude, i.ac_phase), (0., 0.));
        assert_eq!(i.value, 2e-3);
        assert_eq!(v.node_n, i.node_n);
    }
}

#[test]
fn ac_and_dc_use_only_their_own_excitations() {
    let circuit = parse_netlist(
        "V1 v 0 DC 3 AC 2 90 DISTOF1 10m\n\
         I1 0 i DC 2m DISTOF1 1m 45 AC 3m -90\nRi i 0 1k\n\
         V2 vd 0 DISTOF1 1\nI2 0 id DISTOF1 10m\nRid id 0 1k\n\
         V3 quiet 0 AC 1\nI3 0 i DC 0\n",
    )
    .unwrap();
    let v = source::<VoltageSource>(&circuit, "V1").node_p - 1;
    let i = source::<CurrentSource>(&circuit, "I1").node_n - 1;
    let vd = source::<VoltageSource>(&circuit, "V2").node_p - 1;
    let id = source::<CurrentSource>(&circuit, "I2").node_n - 1;
    assert_eq!(source::<VoltageSource>(&circuit, "V3").disto_f1, None);
    assert_eq!(source::<CurrentSource>(&circuit, "I3").disto_f1, None);
    let dc = DCAnalysis::new().run(&circuit).unwrap();
    let ac = ACAnalysis::new(1000., 1000., 1).run(&circuit).unwrap();
    for (node, bias, imaginary) in [(v, 3., 2.), (i, 2., -3.), (vd, 0., 0.), (id, 0., 0.)] {
        assert!((dc[node] - bias).abs() < 1e-7);
        let phasor = ac[0].voltages[node];
        assert!(phasor.re.abs() < 1e-7 && (phasor.im - imaginary).abs() < 1e-7);
    }
}

#[test]
fn malformed_or_two_tone_sources_report_device_and_clause() {
    for tail in [
        "DISTOF1",
        "DISTOF1 AC 1",
        "DC 1 DISTOF1 PWL(0 1)",
        "AC 2 DISTOF1 1 10 20",
        "DISTOF1 1e309",
        "DISTOF1 1e-3 {1 / 0}",
        "DISTOF1 {missing}",
        "DISTOF1 1 {missing}",
        "DISTOF1 {V(out)}",
        "DISTOF1 1 TIME",
        "DISTOF1 {1 + 3",
        "DISTOF1 1 DISTOF1 2",
        "DISTOF1 1 DISTOF2 2",
        "AC 1 DISTOF2 2",
        "DISTOF2 1",
    ] {
        for name in ["Vin", "Iin"] {
            let card = format!("{name} out ref {tail}\n");
            let nested = format!("X1 out ref Cell\n.subckt Cell out ref\n{card}.ends\n");
            for (deck, device) in [(&card, name.to_owned()), (&nested, format!("X1.{name}"))] {
                let Some(error) = parse_netlist(deck).err() else {
                    panic!("accepted {deck}");
                };
                let message = error.to_string();
                assert!(
                    message.contains(&device) && message.contains("DISTOF"),
                    "{message}"
                );
            }
        }
    }
}

#[test]
fn invalid_typed_tones_and_non_dc_step_sources_are_rejected() {
    for name in ["V1", "I1"] {
        let mut doc = parse_netlist_document(&format!("{name} out 0 1\n")).unwrap();
        for excitation in [(f64::INFINITY, 0.), (1., f64::NAN)] {
            let ComponentPayload::IndependentSource { signal } = &mut doc.components[0].payload
            else {
                panic!("expected a source");
            };
            signal.disto_f1 = Some(excitation);
            assert!(matches!(
                assemble_document_with_source_fallback(&doc),
                Err(SpicError::Circuit(message)) if message.contains(name) && message.contains("DISTOF1")
            ));
        }
    }
    let prepared =
        parse_prepared_netlist(".param load=1k\nV1 in 0 DC 2 DISTOF1 1\nR1 in 0 {load}\n")
            .unwrap()
            .without_source_text();
    assert!(matches!(
        ParamSweepAnalysis::new().sweep_prepared(&prepared, "load", 1000., 2000., 2),
        Err(SpicError::Analysis(message)) if message.contains("V1")
    ));
}
