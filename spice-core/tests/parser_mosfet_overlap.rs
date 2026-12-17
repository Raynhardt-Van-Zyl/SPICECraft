use spice_core::{
    circuit::{
        elements::{Mosfet, MosfetModel},
        Circuit,
    },
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    netlist::{assemble_document, assemble_document_with_source_fallback, NetlistDocument},
    parser::{parse_netlist, parse_netlist_document, parse_prepared_netlist},
};

const KEYS: [&str; 3] = ["CGSO", "CGDO", "CGBO"];

fn model<'a>(circuit: &'a Circuit, name: &str) -> &'a MosfetModel {
    &circuit
        .elements()
        .iter()
        .find(|element| element.get_name() == name)
        .and_then(|element| element.as_any().downcast_ref::<Mosfet>())
        .unwrap_or_else(|| panic!("missing MOSFET {name}"))
        .model
}

fn coefficients(model: &MosfetModel) -> [f64; 3] {
    [model.cgso, model.cgdo, model.cgbo]
}

#[test]
fn omitted_overlap_coefficients_default_independently_to_zero() {
    assert_eq!(coefficients(&MosfetModel::default()), [0.; 3]);
    let circuit = parse_netlist(
        "M1 d g s b legacy
M2 d g s b nn
M3 d g s b pp
M4 d g s b zero
.MODEL nn NMOS(CGSO=2n)
.MODEL pp PMOS(CGBO=3n)
.MODEL zero NMOS(CGSO=0 CGDO=0 CGBO=0)
",
    )
    .unwrap();
    for (name, expected) in [
        ("M1", [0.; 3]),
        ("M2", [2e-9, 0., 0.]),
        ("M3", [0., 0., 3e-9]),
        ("M4", [0.; 3]),
    ] {
        assert_eq!(coefficients(model(&circuit, name)), expected, "{name}");
    }
}

#[test]
fn grouped_model_expressions_reach_nested_typed_and_legacy_instances_in_farads_per_metre() {
    let card = "M1 d g s b nm W={factor * 3u}";
    let definitions = ".MODEL NM NMOS(W=1u L=2u cgso={max(factor * 1n, 500p)}
+ CGDO = 'factor * 3n / 2' CgBo = {500p + factor * 250p})
.PARAM factor=2
";
    let deck = format!(
        "X1 d g s b pair
.SUBCKT pair d g s b
X2 d g s b channel
.ENDS
.SUBCKT channel d g s b
{card}
.ENDS
{definitions}"
    );
    let mut document = parse_netlist_document(&deck).unwrap();
    document.source_text.clear();
    document.models[0].source_line.clear();
    let typed = assemble_document(&document).unwrap();
    let prepared = parse_prepared_netlist(&deck).unwrap().without_source_text();
    let session = SimulationSession::from_prepared(prepared).unwrap();
    let flat = NetlistDocument::new(format!("{card}\nDlegacy d 0\n{definitions}"));
    let legacy = assemble_document_with_source_fallback(&flat).unwrap();
    for m in [
        model(&typed.circuit, "X1.X2.M1"),
        model(session.circuit(), "X1.X2.M1"),
        model(&legacy.circuit, "M1"),
    ] {
        assert!((m.width - 6e-6).abs() < 1e-18);
        assert_eq!(m.length, 2e-6);
        for (actual, expected) in coefficients(m).into_iter().zip([2e-9, 3e-9, 1e-9]) {
            assert!((actual - expected).abs() < 1e-22, "{actual} vs {expected}");
        }
    }
    document.models[0].parameters.insert("CGDO".into(), 0.);
    let edited = assemble_document(&document).unwrap();
    assert_eq!(model(&edited.circuit, "X1.X2.M1").cgdo, 0.);
}

#[test]
fn negative_or_nonfinite_coefficients_cannot_fall_back_to_an_unchanged_model() {
    for key in KEYS {
        for value in ["-1p", "1e309", "{1 / 0}", "{missing}"] {
            let deck = format!("Mbad d g s b PM\n.MODEL PM PMOS({key}={value})\n");
            assert!(parse_netlist(&deck).is_err(), "{deck}");
            let legacy = NetlistDocument::new(format!("{deck}Dlegacy d 0\n"));
            assert!(
                assemble_document_with_source_fallback(&legacy).is_err(),
                "{deck}"
            );
        }

        let mut document =
            parse_netlist_document("Mbad d g s b NM\n.MODEL NM NMOS(CGSO=1n CGDO=2n CGBO=3n)\n")
                .unwrap();
        for value in [-1e-12, f64::INFINITY, f64::NEG_INFINITY, f64::NAN] {
            document.models[0].parameters.insert(key.into(), value);
            for result in [
                assemble_document(&document),
                assemble_document_with_source_fallback(&document),
            ] {
                let Err(error) = result else {
                    panic!("accepted {key}={value}")
                };
                assert!(error.to_string().contains("Mbad"), "{key}={value}: {error}");
            }
        }
    }
}

#[test]
fn capacitance_overflow_is_checked_against_the_final_instance_dimension() {
    // Each operand is finite, but 2 * 1e308 is not. Only the relevant
    // dimension should affect the product, and the instance can override it.
    for (key, dimension) in [("CGSO", "W"), ("CGDO", "W"), ("CGBO", "L")] {
        let deck = format!("M1 d g s b NM {dimension}=2\n.MODEL NM NMOS(W=1 L=1 {key}=1e308)\n");
        assert!(parse_netlist(&deck).is_err(), "{key} * {dimension}");
        let rescued = format!("M1 d g s b NM {dimension}=1\n.MODEL NM NMOS(W=2 L=2 {key}=1e308)\n");
        let circuit = parse_netlist(&rescued).unwrap();
        let m = model(&circuit, "M1");
        assert_eq!(m.width * m.length, 2.);
    }
}

#[test]
fn overlap_coefficients_alone_bind_steps_and_failed_trials_preserve_nominal_bias() {
    for (index, key) in KEYS.into_iter().enumerate() {
        let deck = format!(
            ".PARAM scale=1n overlap={{scale}}
Vdd rail 0 6
Vg gate 0 2
Rload rail out 1k
M1 out gate 0 0 NM W=2 L=2
.MODEL NM NMOS(VTO=1 KP=400u LAMBDA=0 {key}=overlap)
.STEP PARAM scale LIST 0 2n"
        );
        // The gate capacitors draw no DC current. At unit W/L and 1 V
        // overdrive the saturated channel draws 200 uA in both trials.
        let prepared = parse_prepared_netlist(&deck).unwrap().without_source_text();
        let mut session = SimulationSession::from_prepared(prepared).unwrap();
        let RunOutput::ParameterSweep { nodes, result, .. } =
            session.run(AnalysisRequest::Infer).unwrap()
        else {
            panic!("expected parameter sweep for {key}");
        };
        let out = nodes.iter().position(|name| name == "out").unwrap();
        assert_eq!(result.step_values, [0., 2e-9]);
        assert_eq!(result.node_voltages.len(), 2);
        for row in result.node_voltages {
            assert!((row[out] - 5.8).abs() < 1e-8, "{key}: {row:?}");
        }
        for bad in ["-1p", "1e308"] {
            let prepared = parse_prepared_netlist(&format!("{deck} {bad}\n"))
                .unwrap()
                .without_source_text();
            let mut session = SimulationSession::from_prepared(prepared).unwrap();
            let error = session.run(AnalysisRequest::Infer).unwrap_err().to_string();
            assert!(error.contains("M1"), "{key}={bad}: {error}");
            let m = model(session.circuit(), "M1");
            assert_eq!(coefficients(m)[index], 1e-9);
            let RunOutput::OperatingPoint { voltages, .. } =
                session.run(AnalysisRequest::OperatingPoint).unwrap()
            else {
                panic!("expected nominal bias after invalid {key}");
            };
            assert!((voltages[out] - 5.8).abs() < 1e-8);
        }
    }
}
