use spice_core::{
    analysis::ParamSweepAnalysis,
    engine::{AnalysisRequest, ParameterSweepKind, RunOutput, SimulationSession},
    netlist::ParameterStep,
    parser::{parse_netlist_document, parse_prepared_netlist},
};

const DIVIDER: &str = ".TITLE Parameter divider\n\
    .PARAM RVAL=1k\n\
    V1 in 0 10\n\
    RUP in out {RVAL}\n\
    RDOWN out 0 1k\n";

const GAIN: &str = ".TITLE Parameter grid\n.PARAM G=1\nB1 out 0 V={G}\n";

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
fn authored_decimal_step_includes_only_points_on_the_exact_grid() {
    let cases = [
        ("3.3 0.3 -1", vec![3.3, 2.3, 1.3, 0.3]),
        ("-0.3 0.1 0.1", vec![-0.3, -0.2, -0.1, 0.0, 0.1]),
        ("0 0.9999999999999999 1", vec![0.0]),
        ("0 1.0000000000000002 1", vec![0.0, 1.0]),
        ("3.3mA 3e-4A -1e0mA", vec![0.0033, 0.0023, 0.0013, 0.0003]),
        ("1e-1kOhm 3e-4MEGOhm 100V", vec![100.0, 200.0, 300.0]),
        ("+2.50 2.5 -1", vec![2.5]),
    ];
    for (operands, expected) in cases {
        let mut session =
            SimulationSession::from_netlist(&format!("{GAIN}.STEP PARAM G {operands}\n")).unwrap();
        let RunOutput::ParameterSweep { result, .. } = session.run(AnalysisRequest::Infer).unwrap()
        else {
            panic!("expected parameter step for {operands}");
        };
        assert_eq!(result.step_values, expected, "{operands}");
        for (voltage, expected) in result.node_voltages.iter().zip(expected) {
            close(voltage[0], expected);
        }
        close(operating_voltage(&mut session, "out"), 1.0);
    }
}

#[test]
fn explicit_increment_reuses_exact_grid_after_source_text_is_dropped() {
    let prepared = parse_prepared_netlist(GAIN).unwrap().without_source_text();
    let step = ParameterStep::from_literals("g", "3.3V", "0.3V", "-1").unwrap();
    assert_eq!(
        (step.start(), step.stop(), step.increment()),
        (3.3, 0.3, -1.0)
    );
    let result = ParamSweepAnalysis::new()
        .sweep_step(&prepared, &step)
        .unwrap();
    assert_eq!(result.step_values, [3.3, 2.3, 1.3, 0.3]);
}

#[test]
fn authored_decimal_step_refuses_unrepresentable_or_excessive_grids() {
    let cases = [
        ("0 1.00000000000000001 1", "advance"),
        ("10000000000000000 10000000000000001 2", "advance"),
        ("0 1 -0", "nonzero increment"),
        ("0 1 1e-999", "increment must be a finite"),
        ("0 1e400 1", "stop must be a finite"),
        ("0 1 1e-6", "exceeds 1000000 samples"),
        ("0 1 1e-308", "exceeds 1000000 samples"),
    ];
    for (operands, expected) in cases {
        let mut session =
            SimulationSession::from_netlist(&format!("{GAIN}.STEP PARAM G {operands}\n")).unwrap();
        let error = session.run(AnalysisRequest::Infer).unwrap_err().to_string();
        assert!(error.contains(expected), "{operands}: {error}");
        close(operating_voltage(&mut session, "out"), 1.0);
    }

    let oversized = format!("1{}e-1024", "0".repeat(1024));
    let error = ParameterStep::from_literals("G", &oversized, "2", "1").unwrap_err();
    assert!(error.to_string().contains("at most 1024 bytes"));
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
         RUP in out {1k/(2-DELTA)}\n\
         RDOWN out 0 1k\n",
    )
    .unwrap();

    assert!(session.run(request("DELTA", 1.0, 1.5)).is_ok());
    let error = session
        .run(request("DELTA", 1.0, 3.0))
        .unwrap_err()
        .to_string();
    assert!(error.contains("RUP"), "{error}");
    close(operating_voltage(&mut session, "out"), 5.0);
}

#[test]
fn unstamped_passive_values_follow_their_domain_before_dc_solving() {
    let cases = [
        ("Rbad 0 0 {G}", 1.0, 0.0, "Rbad", "positive"),
        ("Rbad 0 0 {G}", -2.0, -1.0, "Rbad", "positive"),
        ("Cbad 0 0 {G}", 1.0, -1.0, "Cbad", "nonnegative"),
        ("Lbad unused 0 {G}", 1.0, -1.0, "Lbad", "nonnegative"),
    ];
    for (component, start, stop, name, reason) in cases {
        let mut session = SimulationSession::from_netlist(&format!("{GAIN}{component}\n")).unwrap();
        let error = session
            .run(request("G", start, stop))
            .unwrap_err()
            .to_string();
        assert!(error.contains(name) && error.contains(reason), "{error}");
        close(operating_voltage(&mut session, "out"), 1.0);

        if name != "Rbad" {
            assert!(session.run(request("G", 1.0, 0.0)).is_ok());
        }
    }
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
fn derived_globals_follow_the_target_in_declaration_order_without_source_text() {
    let deck = ".PARAM Base=1k Pair={2 * BASE}\n\
                .PARAM upper={pAiR + 500} lower={base + 500}\n\
                V1 in 0 10\nRup in out {upper}\nRdown out 0 {lower}\n\
                Bcheck monitor 0 V={upper / 1k}\n.STEP PARAM bASe 3k 1k -1k\n";
    let prepared = parse_prepared_netlist(deck).unwrap().without_source_text();
    assert!(prepared.document().source_text.is_empty());
    let mut session = SimulationSession::from_prepared(prepared).unwrap();
    // Neither BASE nor PAIR occurs directly in a component. Overriding PAIR
    // must replace its formula while leaving the sibling LOWER at nominal.
    for (sweep, grid, override_pair) in [
        (AnalysisRequest::Infer, [3e3, 2e3, 1e3], false),
        (request("pair", 2e3, 4e3), [2e3, 3e3, 4e3], true),
        (AnalysisRequest::Infer, [3e3, 2e3, 1e3], false),
    ] {
        let RunOutput::ParameterSweep { nodes, result, .. } = session.run(sweep).unwrap() else {
            panic!("expected parameter sweep");
        };
        assert_eq!(result.step_values, grid);
        assert_eq!(result.node_voltages.len(), grid.len());
        let out = nodes.iter().position(|name| name == "out").unwrap();
        let monitor = nodes.iter().position(|name| name == "monitor").unwrap();
        for (row, step) in result.node_voltages.iter().zip(grid) {
            let base = if override_pair { 1e3 } else { step };
            let pair = if override_pair { step } else { 2. * base };
            let upper = pair + 500.;
            let lower = base + 500.;
            close(row[out], 10. * lower / (upper + lower));
            close(row[monitor], upper / 1e3);
        }
        close(operating_voltage(&mut session, "out"), 3.75);
        close(operating_voltage(&mut session, "monitor"), 2.5);
    }
}

#[test]
fn the_same_trial_value_drives_an_independent_source_and_its_load() {
    let deck = ".PARAM RVAL=1k\nV1 in 0 {RVAL}\nRUP in out {RVAL}\nRDOWN out 0 1k\n";
    let mut session = SimulationSession::from_netlist(deck).unwrap();
    let RunOutput::ParameterSweep { nodes, result, .. } =
        session.run(request("RVAL", 500., 1500.)).unwrap()
    else {
        panic!("expected parameter sweep");
    };
    let input = nodes.iter().position(|name| name == "in").unwrap();
    let out = nodes.iter().position(|name| name == "out").unwrap();
    assert_eq!(result.step_values, [500., 1000., 1500.]);
    assert_eq!(result.node_voltages.len(), 3);
    for (row, resistance) in result.node_voltages.iter().zip(result.step_values) {
        close(row[input], resistance);
        close(row[out], resistance * 1e3 / (resistance + 1e3));
    }
    close(operating_voltage(&mut session, "out"), 500.);
}

#[test]
fn pure_dc_sources_can_be_the_only_consumer_of_a_derived_global() {
    for (source, sign) in [
        ("V1 out 0 stage", 1.),
        ("V1 out 0 dC {max(stage, -4)} ; grouped", 1.),
        ("I1 0 out (stage * 1m)", 1.),
        ("I1 out 0 DC 'stage * 1m'", -1.),
    ] {
        let deck = format!(
            ".PARAM drive=1 stage={{2 * drive}}\n{source}\nR1 out 0 1k\n\
             .STEP PARAM drive -1 1 1\n"
        );
        let prepared = parse_prepared_netlist(&deck).unwrap().without_source_text();
        let sweep = ParamSweepAnalysis::new();
        let step = prepared.parameter_step().unwrap().unwrap();
        for _ in 0..2 {
            let result = sweep.sweep_step(&prepared, step).unwrap();
            assert_eq!(result.step_values, [-1., 0., 1.]);
            assert_eq!(result.node_voltages.len(), 3);
            for (row, drive) in result.node_voltages.iter().zip(result.step_values) {
                close(row[0], sign * 2. * drive);
            }
        }
        assert_eq!(prepared.document().parameters.scalars["STAGE"], 2.);
        let mut session = SimulationSession::from_prepared(prepared).unwrap();
        close(operating_voltage(&mut session, "out"), sign * 2.);
    }
}

#[test]
fn singular_global_and_source_expressions_abort_a_later_trial_without_mutation() {
    for (body, name) in [
        (".PARAM ratio={1 / (2 - G)}\nV1 out 0 ratio", "ratio"),
        ("Vdrive out 0 DC {1 / (2 - G)}", "Vdrive"),
        ("Idrive 0 out '1m / (2 - G)'", "Idrive"),
    ] {
        let deck = format!(".PARAM G=0\n{body}\nR1 out 0 1k\n.STEP PARAM G 1 3 1\n");
        let prepared = parse_prepared_netlist(&deck).unwrap().without_source_text();
        let mut session = SimulationSession::from_prepared(prepared).unwrap();
        for _ in 0..2 {
            let RunOutput::ParameterSweep { result, .. } =
                session.run(request("G", 1., 1.5)).unwrap()
            else {
                panic!("expected parameter sweep");
            };
            close(result.node_voltages[0][0], 1.);
            close(result.node_voltages[2][0], 2.);
            let error = session.run(AnalysisRequest::Infer).unwrap_err().to_string();
            assert!(
                error
                    .to_ascii_lowercase()
                    .contains(&name.to_ascii_lowercase()),
                "{body}: {error}"
            );
            close(operating_voltage(&mut session, "out"), 0.5);
        }
    }
}

#[test]
fn scalar_dependencies_must_be_declared_first_and_independent_of_time_and_circuit() {
    for invalid in [
        ".PARAM a={missing + 1}",
        ".PARAM a={b + 1} b=2",
        ".PARAM a={b + 1}\n.PARAM b=2",
        ".PARAM a={TIME + 1}",
        ".PARAM a={V(in)}",
        ".PARAM a={I(V1)}",
        "V2 x 0 {missing}",
        "V2 x 0 DC {TIME + 1}",
        "I2 0 x {V(in)}",
        "V2 x 0 {I(V1)}",
    ] {
        let deck = format!("{DIVIDER}{invalid}\n.STEP PARAM RVAL 1k 3k 1k\n");
        assert!(parse_prepared_netlist(&deck).is_err(), "{invalid}");
    }
}

#[test]
fn parameter_sweeps_reject_non_dc_source_clauses_even_with_a_dc_value() {
    for source in [
        "Vextra x 0 DC 1 AC 0",
        "Iextra x 0 1m AC 1m 45",
        "Vextra x 0 {RVAL} DISTOF1 1m",
        "Vextra x 0 DC 1 SIN(0 1 1k)",
        "Iextra x 0 DC 1m PULSE(0 1m 1u)",
        "Vextra x 0 PWL(0 1 1u 2)",
    ] {
        let deck = format!("{DIVIDER}{source}\nRx x 0 1k\n.STEP PARAM RVAL 1k 3k 1k\n");
        let prepared = parse_prepared_netlist(&deck).unwrap().without_source_text();
        let mut session = SimulationSession::from_prepared(prepared).unwrap();
        assert!(session.run(AnalysisRequest::Infer).is_err(), "{source}");
        close(operating_voltage(&mut session, "out"), 5.);
    }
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
            ".PARAM RVAL=1k rval=2k\nV1 in 0 10\nRUP in out {RVAL}\nRDOWN out 0 1k\n",
            "RVAL",
            10.0 / 3.0,
            "repeated .PARAM 'RVAL'",
        ),
        (
            ".PARAM RVAL=1k\n.PARAM rval=1k\nV1 in 0 10\nRUP in out {RVAL}\nRDOWN out 0 1k\n",
            "RVAL",
            5.0,
            "repeated",
        ),
        (
            ".PARAM unused=1 derived={unused + 1}\nV1 out 0 10\n",
            "unused",
            10.0,
            "not used",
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
fn explicit_parameter_step_rejects_malformed_ac_and_accepts_complete_forms() {
    for directive in [".AC LIN 3 1", ".AC LIN 3 ; no bounds", ".AC LIN nope 1 10"] {
        let mut session =
            SimulationSession::from_netlist(&format!("{DIVIDER}{directive}\n")).unwrap();
        let error = session
            .run(request("RVAL", 1e3, 3e3))
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("malformed analysis directive '.AC'"),
            "{directive}: {error}"
        );
        close(operating_voltage(&mut session, "out"), 5.0);
    }

    for directive in [".AC LIN 3 1 10 ; bounds supplied", ".AC 1 10 3"] {
        let mut session =
            SimulationSession::from_netlist(&format!("{DIVIDER}{directive}\n")).unwrap();
        assert!(matches!(
            session.run(request("RVAL", 1e3, 3e3)).unwrap(),
            RunOutput::ParameterSweep { .. }
        ));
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
