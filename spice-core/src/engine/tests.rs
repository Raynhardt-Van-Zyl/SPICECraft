use super::*;
use crate::analysis::ACSweepMode;
use nalgebra::DVector;

#[test]
fn seeded_monte_carlo_uses_private_workers_until_mutable_access() {
    use crate::solver::sparse_solver::take_factorization_counts;
    use std::fmt::Write;

    // Above the sparse solver threshold, one numeric factorization per trial.
    let mut deck = String::from("I1 0 n1 1m\n");
    for i in 1..=110 {
        writeln!(deck, "R{i} n{i} 0 1k").unwrap();
    }
    let mut session = SimulationSession::from_netlist(&deck).unwrap();
    session.set_sweep_workers(2).unwrap();
    let study = MonteCarloAnalysis::new().with_runs(5);
    take_factorization_counts();
    let parallel = session
        .run_seeded_monte_carlo(&study, "n1", None, 42)
        .unwrap();
    assert_eq!(
        session.sweep_executor.take_factorization_counts().1,
        study.runs
    );
    assert_eq!(take_factorization_counts().1, 0);

    session.circuit_mut();
    let serial = session
        .run_seeded_monte_carlo(&study, "n1", None, 42)
        .unwrap();
    assert_eq!(session.sweep_executor.take_factorization_counts().1, 0);
    assert_eq!(take_factorization_counts().1, study.runs);
    assert_eq!(parallel, serial);
}

#[test]
fn session_runs_inferred_ac_from_directive() {
    let mut session = SimulationSession::from_netlist(
        "Engine AC\nV1 in 0 AC 1\nR1 in out 1k\nC1 out 0 1u\n.AC LIN 3 1 5\n.END\n",
    )
    .expect("netlist should parse");

    let output = session.run(AnalysisRequest::Infer).expect("AC should run");

    match output {
        RunOutput::Ac {
            sweep_mode,
            results,
            nodes,
            ..
        } => {
            assert_eq!(sweep_mode, ACSweepMode::Linear);
            assert_eq!(results.len(), 3);
            assert_eq!(nodes, vec!["in", "out"]);
        }
        other => panic!("expected AC output, got {other:?}"),
    }
}

#[test]
fn named_value_helpers_hide_ground_and_preserve_node_names() {
    let session =
        SimulationSession::from_netlist("Engine OP\nV1 in 0 DC 10\nR1 in out 1k\nR2 out 0 1k\n")
            .expect("netlist should parse");
    let values = DVector::from_vec(vec![10.0, 5.0]);

    let named = named_real_values(session.circuit(), &values);

    assert_eq!(named[0].name, "in");
    assert_eq!(named[0].value, 10.0);
    assert_eq!(named[1].name, "out");
    assert_eq!(named[1].value, 5.0);

    let series = named_real_series(
        session.circuit(),
        &[values.clone(), DVector::from_vec(vec![4.0, 2.0])],
    );
    assert_eq!(series[0][1].name, "out");
    assert_eq!(series[0][1].value, 5.0);
    assert_eq!(series[1][0].name, "in");
    assert_eq!(series[1][0].value, 4.0);
}

#[test]
fn sampling_and_sweep_helpers_are_stable_for_surfaces() {
    assert_eq!(points_from_step(0.0, 10.0, 2.5), 5);
    assert_eq!(sampled_indices(10, Some(4)), vec![0, 3, 6, 9]);
    assert_eq!(largest_power_of_two(15), 8);
}

#[test]
fn control_plan_classifies_parsed_control_commands() {
    let session = SimulationSession::from_netlist(
        "Engine Control\nV1 out 0 DC 1\n.control\nrun\nprint v(out)\ntran 1e-3 1e-6\n.endc\n.end\n",
    )
    .expect("netlist should parse");

    let plan = session.control_plan().expect("control plan should exist");

    assert_eq!(plan.commands.len(), 3);
    assert_eq!(plan.commands[0].kind, ControlCommandKind::Run);
    assert_eq!(plan.commands[0].command, "run");
    assert_eq!(plan.commands[1].kind.as_str(), "print");
    assert_eq!(plan.commands[2].kind, ControlCommandKind::Transient);
    assert_eq!(plan.commands[2].command, "tran 0.001 0.000001");
}

#[test]
fn session_runs_broader_analysis_requests() {
    let netlist =
        "Engine Broad\nV1 in 0 DC 10 AC 1\nR1 in out 1k\nR2 out 0 1k\nC1 out 0 1u\n.END\n";

    let mut session = SimulationSession::from_netlist(netlist).expect("netlist should parse");
    assert!(matches!(
        session
            .run(AnalysisRequest::Noise {
                start: 1.0,
                stop: 1_000.0,
                points: 3,
                output_node: "out".to_string(),
                ref_node: "0".to_string(),
            })
            .expect("noise should run"),
        RunOutput::Noise { .. }
    ));

    let mut session = SimulationSession::from_netlist(netlist).expect("netlist should parse");
    assert!(matches!(
        session
            .run(AnalysisRequest::TransferFunction {
                input_source: "V1".to_string(),
                output_node: "out".to_string(),
            })
            .expect("transfer function should run"),
        RunOutput::TransferFunction { .. }
    ));

    let mut session = SimulationSession::from_netlist(netlist).expect("netlist should parse");
    assert!(matches!(
        session
            .run(AnalysisRequest::Sensitivity {
                output_node: "out".to_string(),
            })
            .expect("sensitivity should run"),
        RunOutput::Sensitivity { .. }
    ));

    let mut session = SimulationSession::from_netlist(netlist).expect("netlist should parse");
    assert!(matches!(
        session
            .run(AnalysisRequest::Distortion {
                start: 1_000.0,
                stop: 10_000.0,
                points: 2,
                reference_signal: "out".to_string(),
            })
            .expect("distortion should run"),
        RunOutput::Distortion { .. }
    ));
}

#[test]
fn session_runs_sweeps_and_measurements() {
    let netlist = "Engine Sweep\nV1 in 0 DC 5\nR1 in out 1k\nR2 out 0 1k\n.END\n";
    let mut session = SimulationSession::from_netlist(netlist).expect("netlist should parse");

    let output = session
        .run(AnalysisRequest::ParameterSweep {
            sweep: ParameterSweepKind::Source {
                target: "V1".to_string(),
            },
            start: 0.0,
            stop: 5.0,
            points: 3,
        })
        .expect("parameter sweep should run");

    match output {
        RunOutput::ParameterSweep { result, nodes, .. } => {
            assert_eq!(nodes, vec!["in", "out"]);
            assert_eq!(result.num_points(), 3);
        }
        other => panic!("expected parameter sweep output, got {other:?}"),
    }

    let netlist =
        "Engine Meas\nV1 in 0 PULSE(0 5 0 1u 1u 1m 2m)\nR1 in out 1k\nC1 out 0 1u\n.END\n";
    let mut session = SimulationSession::from_netlist(netlist).expect("netlist should parse");
    let output = session
        .run(AnalysisRequest::TransientMeasurements {
            time_step: 1e-5,
            stop_time: 1e-4,
            measurements: vec![TransientMeasurementRequest {
                name: "out_max".to_string(),
                kind: TransientMeasurementKind::Max,
                node: "out".to_string(),
            }],
        })
        .expect("measurement should run");

    match output {
        RunOutput::TransientMeasurements { results, .. } => {
            assert_eq!(results.len(), 1);
            assert_eq!(results[0].kind, TransientMeasurementKind::Max);
        }
        other => panic!("expected measurement output, got {other:?}"),
    }
}

#[test]
fn session_exports_results_through_engine_facade() {
    let path = std::env::temp_dir().join(format!(
        "rs_spice_engine_export_{}_{}.csv",
        std::process::id(),
        std::thread::current().name().unwrap_or("test")
    ));
    let path_text = path.to_string_lossy().to_string();
    let mut session = SimulationSession::from_netlist(
        "Engine Export\nV1 in 0 DC 10\nR1 in out 1k\nR2 out 0 1k\n",
    )
    .expect("netlist should parse");

    let summary = session
        .export(ExportRequest {
            analysis: AnalysisRequest::OperatingPoint,
            format: ExportFormat::Csv,
            output_path: path_text.clone(),
        })
        .expect("export should succeed");

    assert_eq!(summary.analysis, "dc");
    assert_eq!(summary.format, ExportFormat::Csv);
    assert!(summary.bytes > 0);
    let contents = std::fs::read_to_string(&path_text).expect("export should write a file");
    let _ = std::fs::remove_file(&path_text);
    assert!(contents.contains("in"));
    assert!(contents.contains("out"));
}
