use spice_core::{
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    netlist::{AnalysisSpec, DistortionSweep},
    parser::{parse_netlist, parse_netlist_full, parse_prepared_netlist, AcSweep},
};

const CIRCUIT: &str = "V1 in 0 DISTOF1 2m\nR1 in out 10k\nR2 out 0 1k\n";

fn check_grid(mut session: SimulationSession, node: &str, grid: &[f64]) {
    let RunOutput::Distortion {
        points,
        reference_signal,
        results,
        ..
    } = session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected distortion sweep")
    };
    assert_eq!(reference_signal, node);
    assert_eq!(points, grid.len());
    assert_eq!(results.len(), points);
    for (sample, &frequency) in results.iter().zip(grid) {
        assert_eq!(sample.frequency, frequency);
        assert_eq!(sample.total_distortion_percent, 0.);
        assert_eq!(sample.total_distortion_dB, f64::NEG_INFINITY);
    }
}

#[test]
fn an_explicit_probe_and_resolved_grid_survive_both_assembly_paths() {
    let deck = format!(
        "{CIRCUIT}.PARAM low=1k n=2\n.print disto v( in , 0 ) ; probe\n.disto oct n low 5k\n"
    );
    let prepared = parse_prepared_netlist(&deck).unwrap().without_source_text();
    let parsed = parse_netlist_full(&deck).unwrap();
    for session in [
        SimulationSession::from_prepared(prepared).unwrap(),
        SimulationSession::from_parsed(parsed).unwrap(),
    ] {
        assert_eq!(
            session.analyses(),
            &[AnalysisSpec::DistortionSweep(DistortionSweep {
                sweep: AcSweep::Octave,
                points: 2,
                start: 1e3,
                stop: 5e3,
                reference_signal: Some("in".into()),
            })]
        );
        let s = 2f64.sqrt();
        check_grid(session, "in", &[1e3, 1e3 * s, 2e3, 2e3 * s, 4e3]);
    }
}

#[test]
fn defaults_select_out_or_output_and_legacy_lines_execute() {
    let circuit = parse_netlist(CIRCUIT).unwrap();
    let legacy = AnalysisSpec::Distortion(".DISTO LIN 1 10 30".into());
    check_grid(
        SimulationSession::new(circuit, vec![legacy]),
        "out",
        &[10., 20., 30.],
    );
    let deck = format!("{}.DISTO DEC 1 10 350\n", CIRCUIT.replace("out", "output"));
    check_grid(
        SimulationSession::from_netlist(&deck).unwrap(),
        "output",
        &[10., 100.],
    );
    let deck = "V1 drive 0 DISTOF1 1\n.DISTO DEC 3 100 100\n";
    check_grid(
        SimulationSession::from_netlist(deck).unwrap(),
        "drive",
        &[100.],
    );
}

#[test]
fn malformed_ambiguous_and_nested_distortion_requests_fail() {
    for tail in [
        ".DISTO",
        ".DISTO 1 10 100",
        ".DISTO DEC 1 1 10 0.9",
        ".DISTO DEC 1.5 1 10",
        ".DISTO OCT 0 100 200",
        ".DISTO LIN 3 0 1",
        ".DISTO LIN 1 1 1",
        ".DISTO OCT 1 20 10",
        ".PRINT DISTO V(in)",
        ".DISTO DEC 1 1 10\n.PRINT DISTO I(V1)",
        ".DISTO DEC 1 1 10\n.PRINT DISTO V(in) V(out)",
        ".DISTO DEC 1 1 10\n.PRINT DISTO V(in,out)",
        ".DISTO DEC 1 1 10\n.PRINT DISTO V(in)\n.PRINT DISTO V(out)",
        ".DISTO DEC 1 1 10\n.PRINT DISTO V(in)\n.DISTO LIN 1 2 3",
        ".SUBCKT a b c\n.DISTO DEC 1 1 10\n.ENDS",
        ".SUBCKT a b c\n.PRINT DISTO V(b)\n.ENDS\n.DISTO DEC 1 1 10",
    ] {
        assert!(
            SimulationSession::from_netlist(&format!("{CIRCUIT}{tail}\n")).is_err(),
            "{tail}"
        );
    }
    let deck = format!("{CIRCUIT}.CONTROL\n.DISTO DEC 1 1 10\n.PRINT DISTO V(in)\n.ENDC\n");
    assert!(SimulationSession::from_netlist(&deck)
        .unwrap()
        .analyses()
        .is_empty());
}

#[test]
fn missing_probe_drive_or_representable_grid_fails_cleanly() {
    for deck in [
        format!("{CIRCUIT}.DISTO DEC 1 1 10\n.PRINT DISTO V(missing)\n"),
        format!("{CIRCUIT}.DISTO DEC 1 1 10\n.PRINT DISTO V(0)\n"),
        format!("{CIRCUIT}.DISTO LIN 999999 1 10\n"),
        "V1 out 0 AC 1 DISTOF1 0\n.DISTO DEC 1 1 10\n".into(),
    ] {
        let mut session = SimulationSession::from_netlist(&deck).unwrap();
        assert!(session.run(AnalysisRequest::Infer).is_err(), "{deck}");
    }
}
