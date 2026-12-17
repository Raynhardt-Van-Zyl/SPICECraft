use spice_core::{
    analysis::{DCAnalysis, ParamSweepAnalysis},
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    netlist::ParameterStep,
    parser::parse_prepared_netlist,
};

const BIAS: &str = "Vdd rail 0 6\nVg gate 0 2\nRload rail out 1k\n.param scale=1\n";
const MOS: &str = ".model Channel NMOS (LEVEL=1 VTO=1 KP=400u LAMBDA=0)";
const JFET: &str = ".model Channel NJF (VTO=-1 BETA=200u IS=0 LAMBDA=0)";

// Both devices have a 1 V overdrive, and all drain voltages exceed 1 V.
// In saturation, Id = KP*(W/L)/2 for the MOSFET and BETA*AREA*M for
// the JFET at this bias. Include the 1 pS node shunt in the load line.
fn check_drain(voltage: f64, factor: f64) {
    let expected = (6. - 1e3 * 200e-6 * factor) / (1. + 1e3 * 1e-12);
    assert!(expected > 1.);
    assert!(
        (voltage - expected).abs() < 1e-8,
        "factor={factor}, got {voltage} V, expected {expected} V"
    );
}

fn check_sweep(body: &str, factor: impl Fn(f64) -> f64) {
    let deck = format!("{BIAS}{body}\n.step param sCaLe LIST 3 .5 2 3\n");
    let prepared = parse_prepared_netlist(&deck).unwrap().without_source_text();
    let mut session = SimulationSession::from_prepared(prepared).unwrap();
    let out = session.circuit().get_node_index("out").unwrap() - 1;
    let RunOutput::ParameterSweep { result, .. } = session
        .run(AnalysisRequest::Infer)
        .unwrap_or_else(|error| panic!("{body}: {error}"))
    else {
        panic!("expected parameter sweep for {body}");
    };
    assert_eq!(result.step_values, [3., 0.5, 2., 3.]);
    assert_eq!(result.node_voltages.len(), 4);
    for (&scale, row) in result.step_values.iter().zip(&result.node_voltages) {
        check_drain(row[out], factor(scale));
    }
    let nominal = DCAnalysis::new().run(session.circuit()).unwrap();
    check_drain(nominal[out], factor(1.));
}

#[test]
fn a_named_model_can_be_the_only_consumer_of_the_stepped_parameter() {
    for body in [
        "M1 out gate 0 0 Channel W=1u L=1u\n\
         .model channel NMOS (VTO=1 KP={scale * 400u} LAMBDA=0)",
        "J1 out 0 0 Channel\n\
         .model CHANNEL NJF (VTO=-1 BETA='scale * 200u' IS=0 LAMBDA=0)",
    ] {
        check_sweep(body, |scale| scale);
    }
}

#[test]
fn mosfet_width_and_length_can_vary_independently() {
    check_sweep(
        &format!("M1 out gate 0 0 Channel W={{scale*1u}} L=1u\n{MOS}"),
        |scale| scale,
    );
    check_sweep(
        &format!("M1 out gate 0 0 Channel W=1u L={{scale*1u}}\n{MOS}"),
        f64::recip,
    );
}

#[test]
fn continued_geometry_expressions_rebind_width_and_length_together() {
    let body = format!(
        "M1 out gate 0 0 Channel w = {{max(scale,\n\
         + 0.25) * 1u}} l = '1u * (1 + scale)'\n{MOS}"
    );
    check_sweep(&body, |scale| scale / (1. + scale));
}

#[test]
fn mosfet_model_width_is_a_target_only_for_instances_that_inherit_it() {
    let deck = format!(
        "{BIAS}M1 out gate 0 0 Channel W=1u\n\
         .model Channel NMOS (VTO=1 KP=400u W={{scale*1u}} L=1u)\n\
         .step param scale 1 3 1\n"
    );
    let mut session = SimulationSession::from_netlist(&deck).unwrap();
    assert!(session.run(AnalysisRequest::Infer).is_err());

    let both = format!("{deck}Raux rail aux 1k\nM2 aux gate 0 0 Channel\n");
    let prepared = parse_prepared_netlist(&both).unwrap().without_source_text();
    let mut session = SimulationSession::from_prepared(prepared).unwrap();
    let fixed = session.circuit().get_node_index("out").unwrap() - 1;
    let varying = session.circuit().get_node_index("aux").unwrap() - 1;
    let RunOutput::ParameterSweep { result, .. } = session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected a model geometry sweep");
    };
    assert_eq!(result.node_voltages.len(), 3);
    for (row, scale) in result.node_voltages.iter().zip([1., 2., 3.]) {
        check_drain(row[fixed], 1.);
        check_drain(row[varying], scale);
    }
}

#[test]
fn nominal_unit_jfet_area_and_multiplier_retain_their_dependencies() {
    for options in ["{scale}", "AREA={scale}", "M={scale}"] {
        check_sweep(&format!("J1 out 0 0 Channel {options}\n{JFET}"), |scale| {
            scale
        });
    }
    check_sweep(
        &format!("J1 out 0 0 Channel AREA={{scale}} M={{scale}}\n{JFET}"),
        |scale| scale * scale,
    );
}

#[test]
fn instance_scaling_does_not_leak_into_another_use_of_the_same_model() {
    let deck = format!(
        "{BIAS}Rref rail mismatch 1k\nJ1 out 0 0 Channel M={{scale}}\n\
         J2 mismatch 0 0 Channel\n.param slope={{scale * 200u}}\n\
         .model Channel NJF (VTO=-1 BETA=slope IS=0 LAMBDA=0)\n.step param scale 1 3 1\n"
    );
    let prepared = parse_prepared_netlist(&deck).unwrap().without_source_text();
    let mut session = SimulationSession::from_prepared(prepared).unwrap();
    let out = session.circuit().get_node_index("out").unwrap() - 1;
    let reference = session.circuit().get_node_index("mismatch").unwrap() - 1;
    let RunOutput::ParameterSweep { result, .. } = session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected a shared-model sweep");
    };
    assert_eq!(result.node_voltages.len(), 3);
    for (row, scale) in result.node_voltages.iter().zip([1., 2., 3.]) {
        check_drain(row[out], scale * scale);
        check_drain(row[reference], scale);
    }
}

#[test]
fn invalid_late_model_or_geometry_aborts_without_mutating_nominal_bias() {
    for body in [
        format!("M1 out gate 0 0 Channel W={{scale*1u}} L=1u\n{MOS}"),
        format!("M1 out gate 0 0 Channel W=1u L={{scale*1u}}\n{MOS}"),
        format!("M1 out gate 0 0 Channel W=1u L='1u / scale'\n{MOS}"),
        format!("J1 out 0 0 Channel AREA={{scale}}\n{JFET}"),
        format!("J1 out 0 0 Channel M={{scale}}\n{JFET}"),
        "M1 out gate 0 0 Channel W=1u L=1u\n.model Channel NMOS(VTO=1 KP={400u*scale})".into(),
        "J1 out 0 0 Channel\n.model Channel NJF(VTO=-1 BETA={200u*scale} IS=0)".into(),
    ] {
        let deck = format!("{BIAS}{body}\n.step param scale LIST 2 0\n");
        let prepared = parse_prepared_netlist(&deck).unwrap().without_source_text();
        // Distinguish a bad later sample from an unsupported card.
        let first = ParameterStep::from_list("scale", &[2.]).unwrap();
        ParamSweepAnalysis::new()
            .sweep_step(&prepared, &first)
            .unwrap_or_else(|error| panic!("{body}: {error}"));
        let mut session = SimulationSession::from_prepared(prepared).unwrap();
        assert!(session.run(AnalysisRequest::Infer).is_err(), "{body}");
        let out = session.circuit().get_node_index("out").unwrap() - 1;
        let nominal = DCAnalysis::new().run(session.circuit()).unwrap();
        check_drain(nominal[out], 1.);
    }
}
