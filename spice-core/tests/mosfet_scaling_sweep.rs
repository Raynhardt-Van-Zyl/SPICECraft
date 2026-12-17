use spice_core::{
    analysis::ParamSweepAnalysis,
    circuit::elements::Mosfet,
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    netlist::{assemble_document_with_source_fallback, ComponentPayload, ParameterStep},
    parser::{parse_netlist, parse_netlist_document, parse_prepared_netlist},
};

const BIAS: &str = "Vdd rail 0 6\nVg gate 0 2\nRload rail out 1k\n.PARAM k=1\n";

fn check_drain(actual: f64, factor: f64) {
    // With Vov = 1 V and KP = 400 µA/V² in saturation, the current is
    // 200 µA times M*W/Leff. Include the 1 pS node shunt in the load line.
    let expected = (6. - 0.2 * factor) / (1. + 1e-9);
    assert!(
        expected > 1. && (actual - expected).abs() < 1e-8,
        "{actual} vs {expected}"
    );
}

fn check_nominal(session: &mut SimulationSession, factor: f64) {
    let RunOutput::OperatingPoint { nodes, voltages } =
        session.run(AnalysisRequest::OperatingPoint).unwrap()
    else {
        panic!("expected nominal bias");
    };
    let out = nodes.iter().position(|name| name == "out").unwrap();
    check_drain(voltages[out], factor);
}

#[test]
fn model_and_instance_expressions_rebind_together_before_geometry_validation() {
    // Every trial has an invalid default Leff, but both instance lengths
    // remain valid. Only M1 scales its multiplier.
    let deck = format!(
        "{BIAS}Rref rail reference 1k
M1 out gate 0 0 nm m = {{k + .5}} L='2u * (1 + k)'
M2 reference gate 0 0 NM L=5u
.MODEL NM NMOS(VTO=1 KP=400u W=2u L=.5u LD={{500n * k}})
.STEP PARAM k LIST 3 .5 2 3"
    );
    let prepared = parse_prepared_netlist(&deck).unwrap().without_source_text();
    let mut session = SimulationSession::from_prepared(prepared).unwrap();
    let RunOutput::ParameterSweep { nodes, result, .. } =
        session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected a multiplier sweep");
    };
    let out = nodes.iter().position(|name| name == "out").unwrap();
    let reference = nodes.iter().position(|name| name == "reference").unwrap();
    assert_eq!(result.step_values, [3., 0.5, 2., 3.]);
    assert_eq!(result.node_voltages.len(), 4);
    for (row, k) in result.node_voltages.iter().zip(result.step_values) {
        check_drain(row[out], (k + 0.5) * 2. / (2. + k));
        check_drain(row[reference], 2. / (5. - k));
    }
    check_nominal(&mut session, 1.);
}

#[test]
fn lateral_diffusion_applies_to_inherited_and_overridden_lengths_on_every_trial() {
    let deck = format!(
        "{BIAS}.PARAM diffusion={{k * 500n}}
Rref rail reference 1k
M1 out gate 0 0 nm
M2 reference gate 0 0 nm L=6u M=1.5
.MODEL NM NMOS(VTO=1 KP=400u W=3u L=4u ld=diffusion)
.STEP PARAM k LIST 0 3 2"
    );
    let prepared = parse_prepared_netlist(&deck).unwrap().without_source_text();
    let mut session = SimulationSession::from_prepared(prepared).unwrap();
    let RunOutput::ParameterSweep { nodes, result, .. } =
        session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected a lateral diffusion sweep");
    };
    let out = nodes.iter().position(|name| name == "out").unwrap();
    let reference = nodes.iter().position(|name| name == "reference").unwrap();
    assert_eq!(result.step_values, [0., 3., 2.]);
    assert_eq!(result.node_voltages.len(), 3);
    for (row, k) in result.node_voltages.iter().zip(result.step_values) {
        check_drain(row[out], 3. / (4. - k));
        check_drain(row[reference], 1.5 * 3. / (6. - k));
    }
    check_nominal(&mut session, 1.);
}

#[test]
fn nested_instances_can_supply_a_valid_length_when_the_model_default_is_too_short() {
    let deck = "X1 out gate cell
.SUBCKT cell d g
M1 d g 0 0 PM L=3u M='copies + .5'
M2 d g 0 0 other
.ENDS
.PARAM copies=2
.MODEL PM PMOS(VTO=-1 KP=400u W=2u L=1u LD=500n)
.MODEL other PMOS(L=1u)";
    let prepared = parse_prepared_netlist(deck).unwrap().without_source_text();
    let session = SimulationSession::from_prepared(prepared).unwrap();
    let device = |name| {
        session
            .circuit()
            .elements()
            .iter()
            .find(|e| e.get_name() == name)
            .and_then(|e| e.as_any().downcast_ref::<Mosfet>())
            .unwrap()
    };
    let scaled = device("X1.M1");
    assert_eq!(scaled.model.multiplier, 2.5);
    assert!((scaled.model.ld - 500e-9).abs() < 1e-18);
    assert!((scaled.model.length - 3e-6).abs() < 1e-18);
    assert!((scaled.model.effective_length() - 2e-6).abs() < 1e-18);
    let (ids, gm, _) = scaled.ids(-2., -3., 0.);
    assert!((ids + 500e-6).abs() < 1e-15);
    assert!((gm - 1e-3).abs() < 1e-15);
    let default = &device("X1.M2").model;
    assert_eq!(default.ld, 0.);
    assert_eq!(default.multiplier, 1.);
    assert_eq!(default.effective_length(), default.length);
}

#[test]
fn invalid_scaling_cannot_be_ignored_or_restored_from_the_source() {
    let deck = "M1 d g 0 0 NM M=2 L=1u\n.MODEL NM NMOS(L=3u LD=100n)";
    for value in [f64::INFINITY, f64::NEG_INFINITY, f64::NAN, -1.] {
        let mut document = parse_netlist_document(deck).unwrap();
        let ComponentPayload::Mosfet { parameters, .. } = &mut document.components[0].payload
        else {
            panic!("expected a typed MOSFET");
        };
        parameters.insert("M".into(), value);
        assert!(assemble_document_with_source_fallback(&document).is_err());
        let mut document = parse_netlist_document(deck).unwrap();
        document.models[0].parameters.insert("LD".into(), value);
        assert!(assemble_document_with_source_fallback(&document).is_err());
    }
    for ld in ["500n", "600n", "1e308"] {
        let deck = format!("M1 d g 0 0 NM L=1u\n.MODEL NM NMOS(L=3u LD={ld})");
        assert!(parse_netlist(&deck).is_err(), "LD={ld}");
    }
}

#[test]
fn invalid_late_scaling_or_overflow_preserves_the_nominal_solution() {
    // W = Leff = 1 m makes the overflow boundary explicit. 7e307 F/m
    // is finite at M=2 but overflows at M=3. Using the drawn length for
    // the gate-to-bulk overlap would make even the first trial fail.
    for (instance, model, last) in [
        ("M=k", "LD=.5", "0"),
        ("M=k", "LD=.5", "-1"),
        // Keep W = 1 in the first two evaluations. The final M and W are
        // individually finite and positive, but their product breaks beta.
        ("M=k W={max(1, k - 2)}", "LD=.5", "1e308"),
        ("M=k W={min(1, k)}", "LD=.5", "1e-200"),
        ("M=1", "LD={(k + 1) / 4}", "3"),
        ("M=1", "LD={(k + 1) / 4}", "-2"),
        ("M=k", "LD=.5 CGSO=7e307", "3"),
        ("M=k", "LD=.5 CGDO=7e307", "3"),
        ("M=k", "LD=.5 CGBO=7e307", "3"),
    ] {
        let deck = format!(
            "{BIAS}M1 out gate 0 0 NM {instance}\n\
             .MODEL NM NMOS(VTO=1 KP=400u W=1 L=2 {model})\n.STEP PARAM k LIST 2 {last}"
        );
        let prepared = parse_prepared_netlist(&deck).unwrap().without_source_text();
        let prefix = ParameterStep::from_list("k", &[2.]).unwrap();
        let trial = ParamSweepAnalysis::new()
            .sweep_step(&prepared, &prefix)
            .unwrap_or_else(|error| panic!("{deck}\n{error}"));
        let mut session = SimulationSession::from_prepared(prepared).unwrap();
        let out = session.circuit().get_node_index("out").unwrap() - 1;
        check_drain(trial.node_voltages[0][out], 2.);
        let error = session.run(AnalysisRequest::Infer).unwrap_err();
        assert!(error.to_string().contains("M1"), "{deck}\n{error}");
        check_nominal(&mut session, 1.);
    }
}
