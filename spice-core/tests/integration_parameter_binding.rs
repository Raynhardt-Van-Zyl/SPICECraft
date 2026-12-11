use spice_core::{
    analysis::ParamSweepAnalysis,
    engine::{AnalysisRequest, ParameterSweepKind, RunOutput, SimulationSession},
    parser::{parse_netlist_document, parse_prepared_netlist},
};

const DIVIDER: &str = ".TITLE Parameter divider\n\
    .PARAM RVAL=1k\n\
    V1 in 0 10\n\
    RUP in out {RVAL}\n\
    RDOWN out 0 1k\n";

fn close(actual: f64, expected: f64) {
    let tolerance = 1e-8 * expected.abs().max(1.0);
    assert!(
        (actual - expected).abs() < tolerance,
        "expected {expected}, got {actual}"
    );
}

fn request(name: &str, start: f64, stop: f64) -> AnalysisRequest {
    AnalysisRequest::ParameterSweep {
        sweep: ParameterSweepKind::Parameter {
            target: name.into(),
        },
        start,
        stop,
        points: 3,
    }
}

fn operating_voltage(session: &mut SimulationSession, node: &str) -> f64 {
    let RunOutput::OperatingPoint { nodes, voltages } =
        session.run(AnalysisRequest::OperatingPoint).unwrap()
    else {
        panic!("expected an operating point");
    };
    voltages[nodes.iter().position(|name| name == node).unwrap()]
}

#[test]
fn prepared_source_free_document_rebinds_the_analytic_divider() {
    let prepared = parse_prepared_netlist(DIVIDER)
        .unwrap()
        .without_source_text();
    assert!(prepared.document().source_text.is_empty());
    assert_eq!(prepared.document().parameters.scalars["RVAL"], 1000.0);

    let samples = ParamSweepAnalysis::new()
        .sweep_prepared(&prepared, "rVaL", 1_000.0, 3_000.0, 3)
        .unwrap();

    assert_eq!(samples.step_values, [1_000.0, 2_000.0, 3_000.0]);
    for (voltages, expected) in samples.node_voltages.iter().zip([5.0, 10.0 / 3.0, 2.5]) {
        assert_eq!(
            voltages.len(),
            2,
            "branch currents must stay out of node data"
        );
        close(voltages[1], expected);
    }
    assert_eq!(prepared.document().parameters.scalars["RVAL"], 1000.0);
    let mut session = SimulationSession::from_prepared(prepared).unwrap();
    close(operating_voltage(&mut session, "out"), 5.0);
}

#[test]
fn inferred_parameter_step_keeps_its_increment_and_original_circuit() {
    let mut session = SimulationSession::from_netlist(&format!(
        "{DIVIDER}.OP\n.step param rVaL 1k 3.5k 1k ; retain increment\n"
    ))
    .unwrap();
    let RunOutput::ParameterSweep { nodes, result, .. } =
        session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected the parsed parameter step");
    };

    assert_eq!(result.step_values, [1_000.0, 2_000.0, 3_000.0]);
    let out = nodes.iter().position(|node| node == "out").unwrap();
    close(result.node_voltages[2][out], 2.5);
    close(operating_voltage(&mut session, "out"), 5.0);
}

#[test]
fn parameter_step_supports_descending_and_decimal_grids() {
    let decks = [
        ("3k 500 -1k", vec![3_000.0, 2_000.0, 1_000.0]),
        ("0.1 0.3 0.1", vec![0.1, 0.2, 0.3]),
        ("0.2 0.3 0.1", vec![0.2, 0.3]),
        ("1000.2 1000.3 0.1", vec![1000.2, 1000.3]),
    ];
    for (range, expected) in decks {
        let mut session =
            SimulationSession::from_netlist(&format!("{DIVIDER}.STEP PARAM RVAL {range}\n"))
                .unwrap();
        let RunOutput::ParameterSweep { result, .. } = session.run(AnalysisRequest::Infer).unwrap()
        else {
            panic!("expected parameter step");
        };
        assert_eq!(result.step_values, expected);
    }
}

#[test]
fn behavioral_sources_use_the_trial_globals() {
    let mut session = SimulationSession::from_netlist(
        ".TITLE Behavioral parameter bindings\n\
         .PARAM GAIN=2\n\
         V1 in 0 3\n\
         BGAIN out 0 V={GAIN*V(in)}\n\
         BBIAS bias 0 V={GAIN+1}\n\
         BSINK sink 0 I={GAIN*1m}\n\
         RRET sink 0 1k\n",
    )
    .unwrap();
    let RunOutput::ParameterSweep { nodes, result, .. } =
        session.run(request("gAIn", 1.0, 3.0)).unwrap()
    else {
        panic!("expected parameter sweep");
    };

    for (sample, gain) in result.node_voltages.iter().zip([1.0, 2.0, 3.0]) {
        assert_eq!(sample.len(), nodes.len());
        for (node, value) in [("out", 3.0 * gain), ("bias", gain + 1.0), ("sink", -gain)] {
            let index = nodes.iter().position(|name| name == node).unwrap();
            close(sample[index], value);
        }
    }
    close(operating_voltage(&mut session, "out"), 6.0);
}

#[test]
fn failed_later_trial_leaves_the_original_operating_point_usable() {
    let mut session = SimulationSession::from_netlist(
        ".TITLE Parameter failure on the second sample\n\
         .PARAM DELTA=1\n\
         V1 in 0 10\n\
         RUP in out {1k/(DELTA-2)}\n\
         RDOWN out 0 1k\n",
    )
    .unwrap();

    let error = session
        .run(request("DELTA", 1.0, 3.0))
        .unwrap_err()
        .to_string();
    assert!(error.contains("RUP"), "{error}");
    close(operating_voltage(&mut session, "out"), 5.0);
}

#[test]
fn dc_time_zero_errors_in_behavioral_trials_are_not_silently_omitted() {
    let mut session = SimulationSession::from_netlist(
        ".TITLE Constant behavioral expression at DC time zero\n\
         .PARAM OFFSET=1\n\
         B1 out 0 V={1/(TIME+OFFSET)}\n",
    )
    .unwrap();

    let error = session
        .run(request("OFFSET", 1.0, -1.0))
        .unwrap_err()
        .to_string();
    assert!(error.contains("B1"), "{error}");
    close(operating_voltage(&mut session, "out"), 1.0);
}

#[test]
fn untracked_dependencies_refuse_the_sweep_without_changing_nominal_assembly() {
    let cases = [
        (
            ".TITLE Conditional topology\n.PARAM RVAL=1\nV1 in 0 10\nRUP in out {1k*RVAL}\n.IF (RVAL>1)\nR2 out 0 1k\n.ELSE\nR3 out 0 2k\n.ENDIF\n",
            "RVAL",
            4.0,
            ".IF",
        ),
        (
            ".TITLE Derived global\n.PARAM BASE=1k RVAL={2*BASE}\nV1 in 0 10\nRUP in out {RVAL}\nRDOWN out 0 1k\n",
            "BASE",
            10.0 / 3.0,
            "RVAL",
        ),
        (
            ".TITLE Dependent independent source\n.PARAM RVAL=1k\nV1 in 0 {RVAL}\nRUP in out {RVAL}\nRDOWN out 0 1k\n",
            "RVAL",
            500.0,
            "V1",
        ),
        (
            ".TITLE Control-local parameter\n.PARAM RVAL=1k\n.CONTROL\n.PARAM RVAL=1k\n.ENDC\nV1 in 0 10\nRUP in out {RVAL}\nRDOWN out 0 1k\n",
            "RVAL",
            5.0,
            ".CONTROL",
        ),
    ];

    for (netlist, target, nominal, expected) in cases {
        let mut session = SimulationSession::from_netlist(netlist).unwrap();
        let error = session
            .run(request(target, 1.0, 3.0))
            .unwrap_err()
            .to_string();
        assert!(error.contains(expected), "{error}");
        close(operating_voltage(&mut session, "out"), nominal);
    }
}

#[test]
fn parameter_step_rejects_invalid_or_incompatible_grids() {
    let cases = [
        (".STEP PARAM RVAL 1k 3k 0\n", "increment"),
        (".STEP PARAM RVAL 1k 3k -1k\n", "increment"),
        (".STEP PARAM RVAL 1e16 1.0000000000000004e16 1\n", "advance"),
        (".STEP PARAM RVAL 1k 3k\n", "requires"),
        (
            ".STEP PARAM RVAL 1k 3k 1k\n.STEP PARAM RVAL 1k 3k 1k\n",
            "only one",
        ),
        (".STEP PARAM RVAL 1k 3k 1k\n.TRAN 1u 2u\n", "DC"),
    ];
    for (directives, expected) in cases {
        let mut session =
            SimulationSession::from_netlist(&format!("{DIVIDER}{directives}")).unwrap();
        let error = session.run(AnalysisRequest::Infer).unwrap_err().to_string();
        assert!(error.contains(expected), "{error}");
        close(operating_voltage(&mut session, "out"), 5.0);
    }
}

#[test]
fn control_block_step_is_not_promoted_to_a_parameter_sweep() {
    let mut session = SimulationSession::from_netlist(&format!(
        "{DIVIDER}.CONTROL\n.STEP PARAM RVAL 1k 3k 1k\n.ENDC\n"
    ))
    .unwrap();
    assert!(matches!(
        session.run(AnalysisRequest::Infer).unwrap(),
        RunOutput::OperatingPoint { .. }
    ));
}

#[test]
fn materialized_or_edited_circuits_do_not_report_unbound_sweep_results() {
    let document = parse_netlist_document(DIVIDER).unwrap();
    let mut materialized = SimulationSession::from_document(&document).unwrap();
    assert!(materialized.run(request("RVAL", 1e3, 3e3)).is_err());
    close(operating_voltage(&mut materialized, "out"), 5.0);

    let mut edited =
        SimulationSession::from_netlist(&format!("{DIVIDER}.STEP PARAM RVAL 1k 3k 1k\n")).unwrap();
    edited.circuit_mut().elements_mut()[0].set_value(12.0);
    assert!(edited.run(AnalysisRequest::Infer).is_err());
    assert!(edited.run(request("RVAL", 1e3, 3e3)).is_err());
    close(operating_voltage(&mut edited, "out"), 6.0);
}
