use spice_core::{
    analysis::DCAnalysis,
    circuit::{
        elements::{CurrentSource, SourceWaveform, VoltageSource},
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
        .find(|item| item.get_name() == name)
        .unwrap()
        .as_any()
        .downcast_ref()
        .unwrap()
}

#[test]
fn grouped_dc_ac_and_sine_operands_survive_continuations_and_materialization() {
    let deck = "Vdrive out 0 {max(a,\n+ b) + 2} AC '2 * max(a, b)' {-phase / 2}\n\
                + SIN ({a - b}, max(a, b) ; the waveform continues\n\
                + {min(2, max(a, b)) * 1k}, 'tick / 2', 0, {phase + 30})\n\
                + DISTOF1 {a * 1m} 'phase - 15'\n\
                .param a=2 b=3 phase=60 tick=2u\n";
    let mut doc = parse_netlist_document(deck).unwrap();
    let ComponentPayload::IndependentSource { signal } = &doc.components[0].payload else {
        panic!("expected a voltage source");
    };
    assert_eq!(signal.disto_f1, Some((2e-3, 45.)));
    doc.source_text.clear();
    doc.components[0].raw_fields.clear();
    doc.components[0].source_line.clear();
    let prepared = parse_prepared_netlist(deck).unwrap().without_source_text();
    // The model-less diode selects flat source fallback.
    let legacy = NetlistDocument::new(format!("{deck}D1 out 0\n"));
    for c in [
        &assemble_document(&doc).unwrap().circuit,
        SimulationSession::from_prepared(prepared)
            .unwrap()
            .circuit(),
        &assemble_document_with_source_fallback(&legacy)
            .unwrap()
            .circuit,
    ] {
        let source = device::<VoltageSource>(c, "Vdrive");
        assert_eq!(
            (source.value, source.ac_magnitude, source.ac_phase),
            (5., 6., -30.)
        );
        assert_eq!(
            source.waveform,
            Some(SourceWaveform::Sin {
                offset: -1.,
                amplitude: 3.,
                frequency: 2e3,
                delay: 1e-6,
                damping: 0.,
                phase_deg: 90.,
            })
        );
    }
}

#[test]
fn pulse_arguments_and_following_dc_clause_use_the_local_source_specification() {
    let circuit = parse_netlist(
        "X1 load drive\n.subckt drive p\n\
         I1 0 p PULSE({-a * 1m}, 'max(a, 3) * 1m', {tick / 2},\n\
         + (tick / 4), {tick / 2}, tick, 'tick * 4')\n\
         + ac {min(5, a) * 1m} '30 + 15' dc {a * 2m}\n\
         .ends\n.param a=2 tick=2u\n",
    )
    .unwrap();
    let i = device::<CurrentSource>(&circuit, "X1.I1");
    assert_eq!((i.value, i.ac_magnitude, i.ac_phase), (4e-3, 2e-3, 45.));
    assert_eq!(
        i.waveform,
        Some(SourceWaveform::Pulse {
            initial: -2e-3,
            pulsed: 3e-3,
            delay: 1e-6,
            rise: 500e-9,
            fall: 1e-6,
            width: 2e-6,
            period: 8e-6,
        })
    );
}

#[test]
fn pwl_nested_functions_preserve_repeated_times_and_implicit_bias() {
    let circuit = parse_netlist(
        ".param t=2u a=2 b=4\nV1 out 0 PWL(0 max(a, min(3, b))\n\
         + {t / 2} 'a + 1', {t / 2} {max(a, b) + 2},\n\
         + t {-a * 2}) AC max(a, b)\n",
    )
    .unwrap();
    let v = device::<VoltageSource>(&circuit, "V1");
    assert_eq!((v.value, v.ac_magnitude, v.ac_phase), (3., 4., 0.));
    assert_eq!(
        v.waveform,
        Some(SourceWaveform::Pwl {
            points: vec![(0., 3.), (1e-6, 3.), (1e-6, 6.), (2e-6, -4.)],
        })
    );
}

#[test]
fn malformed_nonfinite_and_dynamic_operands_report_the_affected_source() {
    for operands in [
        "DC '1 + 2",
        "DC {1 + 2)}",
        "DC {time + 2}",
        "{V(out) + 1}",
        "AC {max(1, missing)} 30",
        "AC 2 '1 / 0'",
        "PULSE(0 {1 + 2} 1u",
        "PULSE(0 {1 + 2}) extra",
        "PULSE(0 {1e300 * 1e300})",
        "SIN(0 {max(1, 2)} 1k))",
        "SIN(0 {max(1, 2} 1k)",
        "SIN(0 'max(1, 2) 1k)",
        "SIN(0 {1 + 2} I(Vx))",
        "PWL(0 1 {2 * 1u})",
        "PWL(0 {missing} 1u 2)",
        "PWL(0 0 {1 / 0} 2)",
    ] {
        let source = format!("Vx out 0 {operands}\n");
        for (deck, name) in [
            (format!(".title bad source\n{source}"), "Vx"),
            (
                format!("X1 out cell\n.subckt cell out\n{source}.ends\n"),
                "X1.Vx",
            ),
        ] {
            let Some(error) = parse_netlist(&deck).err() else {
                panic!("accepted {deck}");
            };
            assert!(error.to_string().contains(name), "{deck}: {error}");
        }
    }
}

#[test]
fn prepared_parameter_steps_rebind_dc_sources_without_changing_the_nominal_bias() {
    // Only the source references LOAD. Each current drive feeds a fixed 1 kΩ
    // resistor, giving the same voltages as the corresponding voltage drive.
    for source in [
        "Vdrive in 0 'load / 1k'",
        "Vdrive in 0 DC {load / 1k}",
        "Idrive 0 in {load * 1u}",
        "Idrive 0 in dc 'load * 1u'",
    ] {
        let deck = format!(".param load=2k\n{source}\nR1 in 0 1k\n.step param load 1k 3k 1k\n");
        let prepared = parse_prepared_netlist(&deck).unwrap().without_source_text();
        let mut session = SimulationSession::from_prepared(prepared).unwrap();
        let RunOutput::ParameterSweep { nodes, result, .. } =
            session.run(AnalysisRequest::Infer).unwrap()
        else {
            panic!("expected a parameter sweep for {source}");
        };
        assert_eq!(nodes, ["in"]);
        assert_eq!(result.step_values, [1000., 2000., 3000.]);
        assert_eq!(result.node_voltages.len(), 3);
        for (row, expected) in result.node_voltages.iter().zip([1., 2., 3.]) {
            assert!((row[0] - expected).abs() < 1e-8, "{source}: {row:?}");
        }
        let RunOutput::OperatingPoint { voltages, .. } =
            session.run(AnalysisRequest::OperatingPoint).unwrap()
        else {
            panic!("expected a nominal DC solution");
        };
        assert!((voltages[0] - 2.).abs() < 1e-8, "{source}");
    }
}

#[test]
fn prepared_parameter_steps_still_reject_waveforms_and_ac_clauses() {
    for drive in ["PWL(0 {load / 1k} 1u 0)", "DC {load / 1k} AC 0"] {
        let deck = format!(
            ".param load=2k\nVdrive in 0 {drive}\nR1 in 0 {{load}}\n.step param load 1k 3k 1k\n"
        );
        let prepared = parse_prepared_netlist(&deck).unwrap().without_source_text();
        let mut session = SimulationSession::from_prepared(prepared).unwrap();
        assert!(matches!(
            session.run(AnalysisRequest::Infer),
            Err(SpicError::Analysis(message)) if message.contains("Vdrive")
        ));
        let RunOutput::OperatingPoint { voltages, .. } =
            session.run(AnalysisRequest::OperatingPoint).unwrap()
        else {
            panic!("expected a nominal DC solution");
        };
        assert_eq!(voltages[0], 2.);
    }
}

#[test]
fn the_other_waveforms_of_ngspice_are_named() {
    for (card, name) in [
        ("EXP(0 1 1u 1u 5u 1u)", "EXP"),
        ("exp (0 1)", "EXP"),
        ("DC 1 AC 1 SFFM(0 1 1k 5 100)", "SFFM"),
        ("DC 0 Am(1 1 1k 1Meg 0)", "AM"),
        ("SIN(0 1 1k) AM", "AM"),
    ] {
        for deck in [
            format!("* t\nV1 a 0 {card}\nR1 a 0 1k\n"),
            format!("* t\nX1 a s\n.subckt s a\nI1 a 0 {card}\nR1 a 0 1k\n.ends\n"),
        ] {
            let error = SimulationSession::from_netlist(&deck).err().unwrap();
            let expected = format!("unsupported waveform '{name}', use SIN, PULSE or PWL");
            assert!(error.to_string().contains(&expected), "{deck}{error}");
        }
    }
    // The exponential function gives a constant.
    let session = SimulationSession::from_netlist("* t\nV1 a 0 exp(1)\nR1 a 0 1k\n").unwrap();
    let voltages = DCAnalysis::new().run(session.circuit()).unwrap();
    assert!((voltages[0] - std::f64::consts::E).abs() < 1e-9);
}
