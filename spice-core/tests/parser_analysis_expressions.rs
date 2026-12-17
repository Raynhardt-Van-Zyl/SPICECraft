use spice_core::{
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    netlist::AnalysisSpec,
    parser::{parse_netlist_document, parse_prepared_netlist},
    SpicError,
};

const CIRCUIT: &str = ".PARAM n=2 edge=9n\nV1 in 0 DC 1 AC 1\nR1 in out 1k\nR2 out 0 1k\n";

#[test]
fn decimal_sweep_scaling_is_preserved_in_multiline_operands() {
    let deck = format!("{CIRCUIT}.DC V1 'n - 2' {{max(edge,\n+ 1n)}} {{( 3n )}}\n");
    let prepared = parse_prepared_netlist(&deck).unwrap().without_source_text();
    let mut session = SimulationSession::from_prepared(prepared).unwrap();
    let RunOutput::DcSweep { result, .. } = session.run(AnalysisRequest::Infer).unwrap() else {
        panic!("expected voltage sweep")
    };
    assert_eq!(result.source_values, [0., 3e-9, 6e-9, 9e-9]);
}

#[test]
fn transient_and_frequency_grids_use_complete_nested_expressions() {
    let deck = format!("{CIRCUIT}.TRAN {{max(1n, 3n)}} 'edge * 2'\n+ {{edge - 9n}} {{6n / n}} UIC ; incomplete {{\n");
    let document = parse_netlist_document(&deck).unwrap();
    assert_eq!(
        document.analyses,
        [AnalysisSpec::TransientUic {
            step: 3e-9,
            stop: 18e-9,
            start: 0.,
            max_step: Some(3e-9)
        }]
    );
    for (directive, output) in [
        (".AC", "ac"),
        (".NOISE V( out , 0 ) V1", "noise"),
        (".DISTO", "disto"),
    ] {
        let deck = format!("{CIRCUIT}{directive} LIN {{n + 1}} 'max(1, n)'\n+ {{n * 10}}\n");
        let document = parse_netlist_document(&deck).unwrap();
        match (&document.analyses[..], output) {
            (
                [AnalysisSpec::AcSweep {
                    points,
                    start,
                    stop,
                    ..
                }],
                "ac",
            ) => assert_eq!((*points, *start, *stop), (3, 2., 20.)),
            ([AnalysisSpec::NoiseSweep(sweep)], "noise") => {
                assert_eq!((sweep.points, sweep.start, sweep.stop), (3, 2., 20.))
            }
            ([AnalysisSpec::DistortionSweep(sweep)], "disto") => {
                assert_eq!((sweep.points, sweep.start, sweep.stop), (3, 2., 20.))
            }
            (other, _) => panic!("unexpected {directive} request {other:?}"),
        }
    }
}

#[test]
fn analysis_bounds_must_be_well_formed_constant_expressions() {
    for invalid in [
        "{n + 1",
        "n + 1}",
        "{(n + 1})",
        "'n + 1",
        "{TIME + 1}",
        "V(in)",
        "{1 + I(V1)}",
        "{1 / 0}",
        "'no_such_param + 1'",
        "{1e-999 + 1}",
        "{max(1,2)} trailing",
    ] {
        let deck = format!("{CIRCUIT}.DC V1 0 {invalid} 1\n");
        assert!(
            matches!(parse_netlist_document(&deck), Err(SpicError::Parse(message)) if message.contains(".DC")),
            "{invalid}"
        );
    }
}
