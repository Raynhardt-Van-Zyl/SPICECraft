use spice_core::{
    analysis::DCAnalysis,
    circuit::{elements::Resistor, Circuit},
    engine::SimulationSession,
    netlist::{
        assemble_document, assemble_document_with_source_fallback, ComponentPayload,
        NetlistDocument, ResistorSpec,
    },
    parser::{parse_netlist, parse_netlist_document, parse_prepared_netlist},
};

fn resistor<'a>(circuit: &'a Circuit, name: &str) -> &'a Resistor {
    circuit
        .elements()
        .iter()
        .find(|e| e.get_name() == name)
        .and_then(|e| e.as_any().downcast_ref())
        .unwrap_or_else(|| panic!("missing resistor {name}"))
}

fn close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() <= 1e-13 * expected.abs(),
        "{actual} vs {expected}"
    );
}

const FLAT: &str = ".TITLE Temperature-dependent loads
Rinline a 0 {base} TC = {slope / 2} TC2={curve * 4}
Rbefore b 0 {base + 1k} rr
Rafter c 0 Alt {base / 2} TC2=0
Rzero d 0 rr 4k tc1=0
Rplain e 0 2k
.MODEL RR R(TC1={slope * 2} TC2=curve TNOM={reference - 5})
.MODEL ALT RES(TC={-slope} TC2={curve * 2} TNOM={reference + 5})
.TEMP 37
.PARAM base=2k slope=2m curve=10u reference=25
";

#[test]
fn inline_and_model_coefficients_survive_typed_prepared_and_legacy_assembly() {
    let mut document = parse_netlist_document(FLAT).unwrap();
    assert_eq!(
        document.components[3].payload,
        ComponentPayload::TemperatureResistor(ResistorSpec {
            value: 4000.,
            model: Some("RR".into()),
            tc1: Some(0.),
            tc2: None,
        }),
    );
    assert_eq!(
        document.components[4].payload,
        ComponentPayload::Passive { value: 2000. }
    );
    document.source_text.clear();
    let prepared = parse_prepared_netlist(FLAT).unwrap().without_source_text();
    let session = SimulationSession::from_prepared(prepared).unwrap();
    let typed = assemble_document(&document).unwrap();
    // The extra model-less diode takes the flat executable fallback.
    let source = NetlistDocument::new(format!("{FLAT}Dlegacy a 0\n"));
    let legacy = assemble_document_with_source_fallback(&source).unwrap();
    for circuit in [&typed.circuit, session.circuit(), &legacy.circuit] {
        for (name, nominal, tc1, tc2, tnom, effective) in [
            ("Rinline", 2000., 1e-3, 40e-6, 27., 2028.),
            ("Rbefore", 3000., 4e-3, 10e-6, 20., 3212.67),
            ("Rafter", 1000., -2e-3, 0., 30., 986.),
            ("Rzero", 4000., 0., 10e-6, 20., 4011.56),
            ("Rplain", 2000., 0., 0., 27., 2000.),
        ] {
            let r = resistor(circuit, name);
            assert_eq!(
                (r.value, r.tnom, r.temperature_c),
                (nominal, tnom, 37.),
                "{name}"
            );
            close(r.tc1, tc1);
            close(r.tc2, tc2);
            close(r.effective_resistance(), effective);
        }
    }
}

#[test]
fn validation_uses_final_instance_coefficients_and_selected_temperature() {
    // This model alone gives -460 ohms at the default 27 C. Both a
    // temperature choice and an explicit zero override can make it valid.
    let base = "Rx x 0 1k rm\n.model rm R(TC=1m TC1=20m TNOM=100)\n";
    assert!(parse_netlist(base).is_err());
    let at_nominal = parse_netlist(&format!("{base}.TEMP 100\n")).unwrap();
    close(resistor(&at_nominal, "Rx").effective_resistance(), 1000.);
    let zero = parse_netlist(&base.replace("1k rm", "1k rm TC1=20m TC=0")).unwrap();
    close(resistor(&zero, "Rx").effective_resistance(), 1000.);

    // A caller's temperature overrides the source, even in the flat
    // fallback that handles a model-less diode.
    for extra in ["", "Dlegacy x 0\n"] {
        let mut source = NetlistDocument::new(format!("{base}{extra}.TEMP 27\n"));
        source.temperature_c = Some(110.);
        let circuit = assemble_document_with_source_fallback(&source)
            .unwrap()
            .circuit;
        close(resistor(&circuit, "Rx").effective_resistance(), 1200.);
    }
}

#[test]
fn typed_edits_replace_stale_model_and_instance_fields_without_reparsing_source() {
    let mut doc = parse_netlist_document(
        "Rx x 0 1k original TC=1m\n.model original R(TC2=2u)\n.model new RES(TC1=2m TC2=5u TNOM=20)\n.temp 40\n",
    ).unwrap();
    doc.components[0].payload = ComponentPayload::TemperatureResistor(ResistorSpec {
        value: 1500.,
        model: Some("NEW".into()),
        tc1: None,
        tc2: Some(0.),
    });
    doc.models[1].parameters.insert("TC1".into(), -0.001);
    doc.temperature_c = Some(50.);
    for assembly in [
        assemble_document(&doc),
        assemble_document_with_source_fallback(&doc),
    ] {
        let circuit = assembly.unwrap().circuit;
        let r = resistor(&circuit, "Rx");
        assert_eq!(
            (r.value, r.tc1, r.tc2, r.tnom, r.temperature_c),
            (1500., -0.001, 0., 20., 50.)
        );
        close(r.effective_resistance(), 1455.);
    }
}

#[test]
fn invalid_typed_edits_cannot_restore_a_valid_original_source() {
    let original = parse_netlist_document(
        "Rx x 0 1k rm\n.model rm R(TC1=1m TC2=1u TNOM=20)\n.model wrong D\n.temp 40\n",
    )
    .unwrap();
    let reject = |doc: &NetlistDocument| {
        assert!(assemble_document(doc).is_err(), "{doc:?}");
        assert!(
            assemble_document_with_source_fallback(doc).is_err(),
            "{doc:?}"
        );
    };
    let edit = |change: fn(&mut ResistorSpec)| {
        let mut doc = original.clone();
        let ComponentPayload::TemperatureResistor(spec) = &mut doc.components[0].payload else {
            panic!("expected typed resistor model");
        };
        change(spec);
        reject(&doc);
    };
    edit(|r| r.model = Some("missing".into()));
    edit(|r| r.model = Some("wrong".into()));
    edit(|r| r.value = f64::NAN);
    edit(|r| r.value = 0.);
    edit(|r| r.tc1 = Some(f64::INFINITY));
    edit(|r| r.tc2 = Some(f64::NAN));
    for (key, value) in [
        ("TC1", f64::NAN),
        ("TC2", f64::NEG_INFINITY),
        ("TNOM", -273.15),
    ] {
        let mut doc = original.clone();
        doc.models[0].parameters.insert(key.into(), value);
        reject(&doc);
    }
}

const CELL: &str = "Ia 0 a 1m
Ib 0 b 2m
Xa a wrapper
Xb b wrapper
.SUBCKT wrapper pin
Xleg pin cell
.ENDS
.SUBCKT cell p
Rtop p mid rr {base / 2} TC=0
Rbottom mid 0 {base} rr TC2={curve - curve}
.ENDS
.MODEL RR R(TC1=1m TC2=curve TNOM=20)
.PARAM base=2k curve=10u
.TEMP 40
";

#[test]
fn nested_instances_share_global_model_and_scalars_but_keep_local_nodes_and_overrides() {
    let mut doc = parse_netlist_document(CELL).unwrap();
    doc.source_text.clear();
    let mixed = NetlistDocument::new(format!("{CELL}Dlegacy unused 0\n"));
    for circuit in [
        assemble_document(&doc).unwrap().circuit,
        assemble_document_with_source_fallback(&mixed)
            .unwrap()
            .circuit,
    ] {
        let voltages = DCAnalysis::new().run(&circuit).unwrap();
        for (scope, node, current) in [("Xa.Xleg", "a", 1e-3), ("Xb.Xleg", "b", 2e-3)] {
            let top = resistor(&circuit, &format!("{scope}.Rtop"));
            let bottom = resistor(&circuit, &format!("{scope}.Rbottom"));
            let pin = circuit.get_node_index(node).unwrap();
            let mid = circuit.get_node_index(&format!("{scope}.mid")).unwrap();
            assert_eq!((top.node_p, top.node_n), (pin, mid));
            assert_eq!((bottom.node_p, bottom.node_n), (mid, 0));
            close(top.effective_resistance(), 1004.);
            close(bottom.effective_resistance(), 2040.);
            assert!((voltages[pin - 1] - current * 3044.).abs() < 1e-7);
            assert!((voltages[mid - 1] - current * 2040.).abs() < 1e-7);
        }
    }
}

#[test]
fn missing_wrong_or_invalid_models_fail_on_flat_and_hierarchical_source_paths() {
    for model in [
        "",
        ".MODEL RR D",
        ".MODEL RR R(TNOM=-273.15)",
        ".MODEL RR RES(RSH=100)",
    ] {
        for load in [
            "Rx out 0 1k rr",
            "Rx out 0 rr 1k",
            "X1 out cell\n.SUBCKT cell p\nRx p 0 rr 1k\n.ENDS",
        ] {
            let deck = format!("I1 0 out 1m\n{load}\n{model}\n");
            assert!(parse_netlist(&deck).is_err(), "{deck}");
            let legacy = NetlistDocument::new(format!("{deck}Dlegacy out 0\n"));
            assert!(
                assemble_document_with_source_fallback(&legacy).is_err(),
                "{deck}"
            );
        }
    }
}
