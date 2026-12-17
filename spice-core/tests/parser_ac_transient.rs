use spice_core::{
    analysis::{ACAnalysis, ACSweepMode},
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    parser::{parse_netlist_document, parse_netlist_full, parse_prepared_netlist},
    SpicError,
};

const SOURCE: &str = "V1 in 0 AC 1\nR1 in 0 1k\n";

fn frequencies(output: RunOutput) -> Vec<f64> {
    let RunOutput::Ac {
        points, results, ..
    } = output
    else {
        panic!("expected AC sweep");
    };
    assert_eq!(points, results.len());
    results.into_iter().map(|result| result.frequency).collect()
}

fn inferred(directive: &str) -> Vec<f64> {
    let mut session = SimulationSession::from_netlist(&format!("{SOURCE}{directive}\n")).unwrap();
    frequencies(session.run(AnalysisRequest::Infer).unwrap())
}

#[test]
fn logarithmic_directives_use_density_without_stretching_the_last_interval() {
    // f_i = f_start * base^(i / density), up to the last point <= f_stop.
    let decade = inferred(".AC DEC 2 1 100");
    assert_eq!(decade.len(), 5);
    for (i, sample) in decade.iter().enumerate() {
        assert!((sample * sample - 10.0_f64.powi(i as i32)).abs() < 1e-10);
    }
    assert_eq!(inferred(".ac dec 2 1 99"), decade[..4]);
    assert_eq!(inferred(".ac dec 1 0.07 0.7"), [0.07, 0.7]);
    assert_eq!(inferred(".AC DEC 1 1 9.999999999999998"), [1.0]);
    assert_eq!(inferred(".AC OCT 5 8 8"), [8.0]);

    let octave = inferred(".PARAM N=1\n.AC oct {N+1} 8 34 ; stop is off-grid");
    assert_eq!(octave.len(), 5);
    for (i, sample) in octave.iter().enumerate() {
        assert!((sample * sample - 64. * 2.0_f64.powi(i as i32)).abs() < 1e-10);
    }
    assert_eq!(octave[4], 32.);
}

#[test]
fn density_survives_materialization_and_wide_spans() {
    let netlist = format!("{SOURCE}.AC DEC 1 1e-250 1e150\n");
    let doc = parse_netlist_document(&netlist).unwrap();
    let mut from_document = SimulationSession::from_document(&doc).unwrap();
    let mut from_parsed =
        SimulationSession::from_parsed(parse_netlist_full(&netlist).unwrap()).unwrap();
    for session in [&mut from_document, &mut from_parsed] {
        let hz = frequencies(session.run(AnalysisRequest::Infer).unwrap());
        assert_eq!(hz.len(), 401);
        assert_eq!(hz[0], 1e-250);
        assert_eq!(hz[250], 1.);
        assert_eq!(hz[400], 1e150);
    }
}

#[test]
fn linear_legacy_and_explicit_rust_sweeps_keep_total_sample_counts() {
    assert_eq!(inferred(".AC LIN 3 0 100"), [0., 50., 100.]);
    assert_eq!(inferred(".AC 1 100 3"), [1., 10., 100.]);
    let mut session = SimulationSession::from_netlist(SOURCE).unwrap();
    for sweep_mode in [ACSweepMode::Octave, ACSweepMode::Decade] {
        let output = session
            .run(AnalysisRequest::Ac {
                start: 1.,
                stop: 100.,
                points: 3,
                sweep_mode,
            })
            .unwrap();
        let grid = frequencies(output);
        assert_eq!(grid.len(), 3);
        assert_eq!(grid[2], 100.);
        let results = ACAnalysis::new(1., 100., 3)
            .with_sweep_mode(sweep_mode)
            .run(session.circuit())
            .unwrap();
        assert_eq!(results.len(), 3);
        assert_eq!(results[2].frequency, 100.);
    }
}

#[test]
fn excessive_density_and_total_limits_are_checked_before_solving() {
    for directive in [
        ".AC DEC 500000 1 1k",
        ".AC OCT 1000001 1 2",
        ".AC LIN 1000001 1 10",
    ] {
        let mut session =
            SimulationSession::from_netlist(&format!("{SOURCE}{directive}\n")).unwrap();
        assert!(
            matches!(session.run(AnalysisRequest::Infer), Err(SpicError::Analysis(message)) if message.contains("1000000"))
        );
    }
}

#[test]
fn invalid_ac_and_transient_cards_cannot_silently_infer_an_operating_point() {
    for directive in [
        ".AC",
        ".AC unknown 3 1 10",
        ".AC DEC 0 1 10",
        ".AC OCT 1.2 1 2",
        ".AC LIN 2 1",
        ".AC LIN 2 0 1 2",
        ".AC OCT 2 0 1",
        ".AC DEC 1 10 {missing}",
        ".TRAN",
        ".TRAN 1u",
        ".TRANS 0 1u",
        ".TRAN 1u 1m UIC UIC",
        ".TRAN 1u bad",
    ] {
        let deck = format!("{SOURCE}{directive}\n");
        assert!(
            matches!(parse_netlist_document(&deck), Err(SpicError::Parse(_))),
            "{directive}"
        );
        assert!(
            matches!(
                SimulationSession::from_netlist(&deck),
                Err(SpicError::Parse(_))
            ),
            "{directive}"
        );

        // A prepared parameter deck must still allow explicit nominal analysis.
        let prepared = parse_prepared_netlist(&format!(".PARAM N=2\n{deck}"))
            .unwrap()
            .without_source_text();
        let mut session = SimulationSession::from_prepared(prepared).unwrap();
        assert!(
            matches!(
                session.run(AnalysisRequest::Infer),
                Err(SpicError::Analysis(_))
            ),
            "{directive}"
        );
        assert!(matches!(
            session.run(AnalysisRequest::OperatingPoint),
            Ok(RunOutput::OperatingPoint { .. })
        ));
    }
}

#[test]
fn transient_accepts_parameters_and_uses_exact_suffix_conversion() {
    let mut session =
        SimulationSession::from_netlist(&format!("{SOURCE}.PARAM N=1\n.TRANS {{N*1n}} 9n; end\n"))
            .unwrap();
    let RunOutput::Transient {
        result,
        time_step,
        stop_time,
        ..
    } = session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected a transient");
    };
    assert_eq!((time_step, stop_time), (1e-9, 9e-9));
    assert_eq!(result.time_points.last().copied(), Some(stop_time));
}
