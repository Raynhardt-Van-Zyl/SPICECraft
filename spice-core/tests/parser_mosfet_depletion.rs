use spice_core::{
    circuit::{
        elements::{Mosfet, MosfetModel},
        Circuit,
    },
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    netlist::{assemble_document, assemble_document_with_source_fallback, NetlistDocument},
    parser::{parse_netlist, parse_netlist_document, parse_prepared_netlist},
};

fn model<'a>(circuit: &'a Circuit, name: &str) -> &'a MosfetModel {
    &circuit
        .elements()
        .iter()
        .find(|device| device.get_name() == name)
        .and_then(|device| device.as_any().downcast_ref::<Mosfet>())
        .unwrap_or_else(|| panic!("missing MOSFET {name}"))
        .model
}

fn junctions(m: &MosfetModel) -> [f64; 5] {
    [m.cbd, m.cbs, m.pb, m.mj, m.fc]
}

#[test]
fn named_models_default_each_junction_independently_and_accept_grading_limits() {
    let defaults = [0., 0., 0.8, 0.5, 0.5];
    assert_eq!(junctions(&MosfetModel::default()), defaults);
    let circuit = parse_netlist(
        "M1 d g s b plain
M2 d g s b drain
M3 d g s b source
.MODEL plain NMOS(LEVEL=1)
.MODEL drain NMOS(LEVEL=1 CBD=1p MJ=0 FC=0)
.MODEL source PMOS(LEVEL=1 CBS=2p MJ=1 FC=.999)",
    )
    .unwrap();
    for (name, expected) in [
        ("M1", defaults),
        ("M2", [1e-12, 0., 0.8, 0., 0.]),
        ("M3", [0., 2e-12, 0.8, 1., 0.999]),
    ] {
        assert_eq!(junctions(model(&circuit, name)), expected, "{name}");
    }
}

#[test]
fn nested_instances_keep_nominal_model_capacitances_per_device() {
    let deck = "X1 d g s b pair
.SUBCKT pair d g s b
M1 d g s b pch M=3
X2 d g s b single
.ENDS
.SUBCKT single d g s b
M2 d g s b PCH M=.5
.ENDS
.MODEL Pch PMOS(LEVEL=1 cbD={size * 1p} cbs='size * 2p'
+ PB = {size / 2} MJ = {1 / (size + 2)} FC=.375)
.PARAM size=2";
    let prepared = parse_prepared_netlist(deck).unwrap().without_source_text();
    let session = SimulationSession::from_prepared(prepared).unwrap();
    for (name, multiplier) in [("X1.M1", 3.), ("X1.X2.M2", 0.5)] {
        let m = model(session.circuit(), name);
        assert_eq!(m.multiplier, multiplier);
        assert_eq!(junctions(m), [2e-12, 4e-12, 1., 0.25, 0.375]);
    }

    // Editing a typed model must affect every use, including nested devices.
    let mut document = parse_netlist_document(deck).unwrap();
    document.source_text.clear();
    document.models[0].source_line.clear();
    document.models[0].parameters.insert("CBD".into(), 0.);
    let assembled = assemble_document(&document).unwrap();
    for name in ["X1.M1", "X1.X2.M2"] {
        assert_eq!(
            junctions(model(&assembled.circuit, name)),
            [0., 4e-12, 1., 0.25, 0.375]
        );
    }
}

#[test]
fn invalid_junction_parameters_are_rejected_even_when_both_capacitances_are_disabled() {
    for (key, bad) in [
        ("CBD", "-1p"),
        ("CBS", "-1p"),
        ("PB", "0"),
        ("PB", "-1"),
        ("MJ", "-.01"),
        ("MJ", "1.01"),
        ("FC", "-.01"),
        ("FC", "1"),
    ] {
        let deck = format!("Mbad d g s b PM\n.MODEL PM PMOS({key}={bad})");
        assert!(parse_netlist(&deck).is_err(), "{deck}");
        let legacy = NetlistDocument::new(format!("{deck}\nDlegacy d 0"));
        assert!(
            assemble_document_with_source_fallback(&legacy).is_err(),
            "{deck}"
        );
    }
    let mut document = parse_netlist_document("Mbad d g s b NM\n.MODEL NM NMOS(LEVEL=1)").unwrap();
    for key in ["CBD", "CBS", "PB", "MJ", "FC"] {
        for bad in [f64::INFINITY, f64::NEG_INFINITY, f64::NAN] {
            document.models[0].parameters.insert(key.into(), bad);
            let Err(error) = assemble_document_with_source_fallback(&document) else {
                panic!("accepted {key}={bad}");
            };
            assert!(error.to_string().contains("Mbad"), "{key}: {error}");
        }
        document.models[0].parameters.remove(key);
    }
}

#[test]
fn lumped_junctions_scale_with_multiplier_only_and_must_remain_representable() {
    for key in ["CBD", "CBS"] {
        let deck = |multiplier: &str, capacitance: &str| {
            format!("M1 d g s b NM M={multiplier} W=4 L=4\n.MODEL NM NMOS({key}={capacitance})")
        };
        // CBD and CBS are in farads. W and L must leave them unchanged.
        assert!(parse_netlist(&deck(".5", "1e308")).is_ok(), "{key}");
        assert!(parse_netlist(&deck("2", "1e308")).is_err(), "{key}");
        assert!(parse_netlist(&deck("1e-200", "1e-200")).is_err(), "{key}");
    }
}

#[test]
fn each_model_operand_binds_a_sweep_and_invalid_late_trials_preserve_nominal_bias() {
    for (key, nominal, valid, bad) in [
        ("CBD", "1p", "0 2p", "1e308"),
        ("CBS", "2p", "1p 0", "1e308"),
        ("PB", ".8", ".7 1", "0"),
        ("MJ", ".4", "0 1", "1.01"),
        ("FC", ".3", ".5 0", "1"),
    ] {
        let storage = if key == "CBD" { "CBS=3p" } else { "CBD=3p" };
        let deck = format!(
            ".PARAM value={nominal} junction={{value}}
Vdd rail 0 6
Vg gate 0 2
Rload rail out 1k
M1 out gate 0 0 nm W=1u L=2u M=2
.MODEL NM NMOS(LEVEL=1 VTO=1 KP=400u {storage} {key}=junction)
.STEP PARAM value LIST {valid}"
        );
        let session = |text: &str| {
            let prepared = parse_prepared_netlist(text).unwrap().without_source_text();
            SimulationSession::from_prepared(prepared).unwrap()
        };
        let mut valid_session = session(&deck);
        let original = junctions(model(valid_session.circuit(), "M1"));
        let RunOutput::ParameterSweep { nodes, result, .. } =
            valid_session.run(AnalysisRequest::Infer).unwrap()
        else {
            panic!("expected sweep of {key}");
        };
        let out = nodes.iter().position(|name| name == "out").unwrap();
        // M*W/L = 1 at 1 V overdrive. The channel draws 200 µA, and the
        // junctions have no DC current regardless of their charge law.
        assert_eq!(result.node_voltages.len(), 2);
        for row in result.node_voltages {
            assert!((row[out] - 5.8).abs() < 1e-8, "{key}: {row:?}");
        }
        assert_eq!(junctions(model(valid_session.circuit(), "M1")), original);
        let mut failed = session(&format!("{deck} {bad}"));
        let error = failed.run(AnalysisRequest::Infer).unwrap_err();
        assert!(error.to_string().contains("M1"), "{key}={bad}: {error}");
        assert_eq!(junctions(model(failed.circuit(), "M1")), original);
        let RunOutput::OperatingPoint { voltages, .. } =
            failed.run(AnalysisRequest::OperatingPoint).unwrap()
        else {
            panic!("expected nominal bias after invalid {key}");
        };
        assert!((voltages[out] - 5.8).abs() < 1e-8);
    }
}
