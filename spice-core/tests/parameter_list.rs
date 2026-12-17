use spice_core::{
    analysis::{ParamSweepAnalysis, StepType},
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    netlist::ParameterStep,
    parser::parse_prepared_netlist,
};

const CHAIN: &str = ".PARAM bias=2m gain={2 * bias} drive={gain + 1m}\n\
    Idrive 0 out DC {drive}\nRload out 0 1k\n";

fn voltage(current: f64) -> f64 {
    current / (1e-3 + 1e-12) // Rload and the node shunt.
}

fn close(actual: f64, expected: f64) {
    assert!((actual - expected).abs() < 1e-10, "{actual} vs {expected}");
}

fn check_nominal(session: &mut SimulationSession, expected: f64) {
    let RunOutput::OperatingPoint { voltages, .. } =
        session.run(AnalysisRequest::OperatingPoint).unwrap()
    else {
        panic!("expected a nominal operating point")
    };
    close(voltages[0], expected);
}

#[test]
fn authored_order_suffixes_and_repetitions_survive_discarding_source_text() {
    let deck = format!(
        "{CHAIN}.OP\n.sTeP pArAm bIaS LiSt +1mA -750uA +2.5e-3A 0\n\
         + 1m -0.75mA -750uA 500u ; keep every sample\n"
    );
    let expected = [1e-3, -750e-6, 2.5e-3, 0., 1e-3, -750e-6, -750e-6, 500e-6];
    let prepared = parse_prepared_netlist(&deck).unwrap().without_source_text();
    assert!(prepared.document().source_text.is_empty());
    let step = prepared.parameter_step().unwrap().unwrap();
    assert_eq!(step.name, "bIaS");
    assert_eq!(step.list_values(), Some(expected.as_slice()));
    assert_eq!(
        (step.start(), step.stop(), step.increment()),
        (1e-3, 500e-6, 0.)
    );
    for mut session in [
        SimulationSession::from_netlist(&deck).unwrap(),
        SimulationSession::from_prepared(prepared).unwrap(),
    ] {
        let RunOutput::ParameterSweep {
            nodes,
            start,
            stop,
            result,
        } = session.run(AnalysisRequest::Infer).unwrap()
        else {
            panic!("expected a parameter list")
        };
        assert_eq!(nodes, ["out"]);
        assert_eq!((start, stop), (1e-3, 500e-6));
        assert!(matches!(result.step_type, StepType::Param { name } if name == "bIaS"));
        assert_eq!(result.step_values, expected);
        assert_eq!(result.node_voltages.len(), expected.len());
        for (row, bias) in result.node_voltages.iter().zip(expected) {
            close(row[0], voltage(2. * bias + 1e-3));
        }
        check_nominal(&mut session, voltage(5e-3));
    }
}

#[test]
fn a_singleton_overrides_a_derived_parameter_and_recomputes_its_dependents() {
    let deck = format!("{CHAIN}.STEP PARAM gain LIST -3m\n");
    let mut session = SimulationSession::from_netlist(&deck).unwrap();
    let RunOutput::ParameterSweep {
        start,
        stop,
        result,
        ..
    } = session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected a one-point parameter list")
    };
    assert_eq!((start, stop), (-3e-3, -3e-3));
    assert_eq!(result.step_values, [-3e-3]);
    assert_eq!(result.node_voltages.len(), 1);
    close(result.node_voltages[0][0], voltage(-2e-3));
    check_nominal(&mut session, voltage(5e-3));
}

#[test]
fn explicit_list_preserves_equal_endpoints_and_close_coordinates() {
    let prepared = parse_prepared_netlist(CHAIN).unwrap().without_source_text();
    let values = [1e-3, 1e-3_f64.next_up(), -0., -2e-3, 1e-3];
    let step = ParameterStep::from_list("gAiN", &values).unwrap();
    assert_eq!(step.name, "gAiN");
    assert_eq!(
        (step.start(), step.stop(), step.increment()),
        (1e-3, 1e-3, 0.)
    );
    assert_eq!(step.list_values(), Some(values.as_slice()));
    let result = ParamSweepAnalysis::new()
        .sweep_step(&prepared, &step)
        .unwrap();
    assert_eq!(result.step_values.len(), values.len());
    assert_eq!(result.node_voltages.len(), values.len());
    for (index, value) in values.into_iter().enumerate() {
        assert_eq!(result.step_values[index].to_bits(), value.to_bits());
        close(result.node_voltages[index][0], voltage(value + 1e-3));
    }
    assert_eq!(prepared.document().parameters.scalars["GAIN"], 4e-3);

    // A zero increment is reserved metadata for lists, not a valid linear step.
    let linear = ParameterStep::from_literals("gain", "1m", "2m", "0").unwrap();
    assert_eq!(linear.list_values(), None);
    assert!(ParamSweepAnalysis::new()
        .sweep_step(&prepared, &linear)
        .is_err());
}

#[test]
fn invalid_list_literals_cannot_silently_become_an_operating_point_or_a_partial_list() {
    for operands in [
        "",
        "; no values",
        "1 NaN",
        "1 -inf",
        "0 1e309",
        "0 1e-999",
        "1 {bias}",
        "1 2+3",
        "1 2,3",
        "1 LIST 2",
    ] {
        let deck = format!("{CHAIN}.STEP PARAM bias LIST {operands}\n");
        let prepared = parse_prepared_netlist(&deck).unwrap().without_source_text();
        assert!(prepared.parameter_step().is_err(), "{operands}");
        let mut session = SimulationSession::from_prepared(prepared).unwrap();
        assert!(session.run(AnalysisRequest::Infer).is_err(), "{operands}");
        check_nominal(&mut session, voltage(5e-3));
    }
}

#[test]
fn explicit_lists_reject_empty_nonfinite_and_oversized_inputs_and_unknown_targets() {
    assert!(ParameterStep::from_list("bias", &[]).is_err());
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(ParameterStep::from_list("bias", &[1., bad, 0.]).is_err());
    }
    assert!(ParameterStep::from_list("bias", &vec![0.; 1_000_001]).is_err());
    let prepared = parse_prepared_netlist(CHAIN).unwrap().without_source_text();
    let step = ParameterStep::from_list("unknown", &[1.]).unwrap();
    assert!(ParamSweepAnalysis::new()
        .sweep_step(&prepared, &step)
        .is_err());
}

#[test]
fn a_late_derived_parameter_failure_preserves_nominal_values() {
    let deck = ".PARAM trim=1 divisor={2 - trim} gain={1 / divisor}\n\
        V1 out 0 DC {gain}\nR1 out 0 1k\n.STEP PARAM trim LIST -1 1.5 0 2\n";
    let prepared = parse_prepared_netlist(deck).unwrap().without_source_text();
    let prefix = ParameterStep::from_list("trim", &[-1., 1.5, 0.]).unwrap();
    let result = ParamSweepAnalysis::new()
        .sweep_step(&prepared, &prefix)
        .unwrap();
    assert_eq!(result.node_voltages.len(), 3);
    for (row, expected) in result.node_voltages.iter().zip([1. / 3., 2., 0.5]) {
        assert_eq!(row.len(), 1);
        close(row[0], expected);
    }
    let mut session = SimulationSession::from_prepared(prepared).unwrap();
    let error = session.run(AnalysisRequest::Infer).unwrap_err().to_string();
    assert!(error.to_ascii_uppercase().contains("GAIN"), "{error}");
    check_nominal(&mut session, 1.);
}
