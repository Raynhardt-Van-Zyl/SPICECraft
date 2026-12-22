use spice_core::{
    analysis::ACSweepMode,
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    parser::parse_prepared_netlist,
    SpicError,
};
use std::{
    fmt::Write,
    ops::ControlFlow::{Break, Continue},
};

#[test]
fn collected_and_visited_rows_match_on_every_grid_and_both_paths() {
    for sections in [2, 110] {
        let mut text = String::from("Vdrive n0 0 AC 1 30\n");
        for i in 1..=sections {
            writeln!(text, "R{i} n{} n{i} 1k\nC{i} n{i} 0 1n", i - 1).unwrap();
        }
        for grid in [".AC LIN 17 0 1600", ".AC DEC 3 10 1k", ".AC OCT 2 1 32"] {
            let prepared = parse_prepared_netlist(&format!("{text}{grid}"))
                .unwrap()
                .without_source_text();
            let mut session = SimulationSession::from_prepared(prepared).unwrap();
            let request = AnalysisRequest::infer_from_specs(session.analyses());
            let RunOutput::Ac { results, .. } = session.run(request.clone()).unwrap() else {
                panic!("expected AC sweep")
            };
            for workers in [1, 4] {
                session.set_sweep_workers(workers).unwrap();
                let RunOutput::Ac {
                    results: collected, ..
                } = session.run(request.clone()).unwrap()
                else {
                    panic!("expected collected AC sweep")
                };
                assert_eq!(collected.len(), results.len());
                let mut count = 0;
                let flow = session
                    .visit_ac(request.clone(), |point| {
                        for expected in [&results[count], &collected[count]] {
                            assert_eq!(point.frequency, expected.frequency);
                            assert_eq!(point.omega, expected.omega);
                            assert_eq!(point.voltages, expected.voltages);
                            assert_eq!(point.branch_currents, expected.branch_currents);
                        }
                        count += 1;
                        Ok(Continue(()))
                    })
                    .unwrap();
                assert_eq!(flow, Continue(()));
                assert_eq!(count, results.len());
            }
        }
    }
}

#[test]
fn failures_stop_in_order_and_an_earlier_consumer_stop_wins() {
    for (workers, loads) in [(1, 0), (4, 0), (4, 100)] {
        // The third point overflows while the first two are valid. Parallel
        // execution can discover that failure before the consumer sees row 2.
        let mut deck = String::from("V1 n 0 AC 1\nR1 n 0 1k\nC1 x 0 1e306\n.AC DEC 1 1 1k\n");
        // Independent grounded loads take the same failure across the
        // compiled AC threshold without changing the observed voltage.
        for i in 0..loads {
            writeln!(deck, "Rpad{i} pad{i} 0 1k").unwrap();
        }
        let mut session = SimulationSession::from_netlist(&deck).unwrap();
        session.set_sweep_workers(workers).unwrap();
        let request = AnalysisRequest::infer_from_specs(session.analyses());
        for outcome in 0..3 {
            let mut seen = Vec::new();
            let result = session.visit_ac(request.clone(), |point| {
                seen.push(point.frequency);
                match (seen.len(), outcome) {
                    (2, 0) => Ok(Break(())),
                    (2, 1) => Err(SpicError::Analysis("consumer".into())),
                    _ => Ok(Continue(())),
                }
            });
            assert_eq!(seen, [1., 10.]);
            match outcome {
                0 => assert_eq!(result.unwrap(), Break(())),
                1 => assert!(matches!(result, Err(SpicError::Analysis(s)) if s == "consumer")),
                _ => {
                    let error = result.unwrap_err().to_string();
                    assert!(
                        error.contains("100 Hz") && error.contains("non-finite"),
                        "{error}"
                    );
                    assert_eq!(session.run(request.clone()).unwrap_err().to_string(), error);
                }
            }
        }
    }
}

#[test]
fn visitor_requires_a_valid_ac_grid_before_any_delivery() {
    let session = SimulationSession::from_netlist("V1 a 0 AC 1\nR1 a 0 1k").unwrap();
    for request in [
        AnalysisRequest::OperatingPoint,
        AnalysisRequest::Infer,
        AnalysisRequest::Ac {
            start: 1.,
            stop: 10.,
            points: 0,
            sweep_mode: ACSweepMode::Linear,
        },
        AnalysisRequest::AcPerInterval {
            start: 0.,
            stop: 100.,
            points_per_interval: 3,
            sweep_mode: ACSweepMode::Decade,
        },
    ] {
        assert!(session
            .visit_ac(request, |_| panic!("invalid sweep delivered a value"))
            .is_err());
    }
}
