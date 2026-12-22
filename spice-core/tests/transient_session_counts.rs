use spice_core::{
    analysis::{TransientAnalysis, TransientStartup::UseInitialConditions, TransientStepCounts},
    engine::{AnalysisRequest, SimulationSession},
    parser::parse_prepared_netlist,
    SpicError,
};
use std::ops::ControlFlow::{Break, Continue};

fn coupled() -> (SimulationSession, AnalysisRequest) {
    let deck = "V1 in 0 1\nR1 in p 1k\nL1 p 0 1m\nR2 s 0 1k\nL2 s 0 1m\n\
                K1 L1 L2 .9999\n.tran 20n 20n UIC";
    let prepared = parse_prepared_netlist(deck).unwrap().without_source_text();
    let session = SimulationSession::from_prepared(prepared).unwrap();
    let request = AnalysisRequest::infer_from_specs(session.analyses());
    (session, request)
}

#[test]
fn session_replays_the_same_coupled_samples_and_counts_at_the_step_floor() {
    let (session, request) = coupled();
    let analysis = TransientAnalysis::new(20e-9, 20e-9);
    let mut expected = Vec::new();
    let mut direct = TransientStepCounts::default();
    let flow = analysis
        .visit_window_with_counts(
            session.circuit(),
            0.,
            None,
            UseInitialConditions,
            &mut direct,
            |sample| {
                expected.push((
                    sample.time,
                    sample.voltages.to_vec(),
                    sample.branch_currents.clone(),
                ));
                Ok(Continue(()))
            },
        )
        .unwrap();
    assert_eq!(flow, Continue(()));
    assert_eq!(expected[1].0, analysis.timestep_controller.min_timestep);

    let mut counts = TransientStepCounts::default();
    let mut index = 0;
    let flow = session
        .visit_transient_with_counts(request, &mut counts, |sample| {
            let (time, volts, currents) = &expected[index];
            assert_eq!(sample.time, *time);
            assert_eq!(sample.voltages, volts);
            assert_eq!(sample.branch_currents, currents);
            index += 1;
            Ok(Continue(()))
        })
        .unwrap();
    assert_eq!(flow, Continue(()));
    assert_eq!(index, counts.accepted + 1);
    assert_eq!(counts, direct);
    assert!(counts.startup_at_minimum);
    assert!(counts.startup_rejections > 0);
    assert_eq!(counts.estimate_solves, 2 * counts.startup_rejections);
    assert_eq!(counts.unavailable_estimates, 0);
}

#[test]
fn nested_explicit_maximum_and_callback_error_keep_independent_counts() {
    let (session, request) = coupled();
    let mut outer = TransientStepCounts::default();
    let mut inner = TransientStepCounts::default();
    let error = session
        .visit_transient_with_counts(request, &mut outer, |sample| {
            if sample.time == 0. {
                return Ok(Continue(()));
            }
            // TMAX below the usual minimum disables the adaptive UIC estimate.
            let capped = AnalysisRequest::TransientDeck {
                time_step: 20e-9,
                stop_time: 20e-9,
                start_time: 1e-11,
                max_step: Some(1e-11),
                uic: true,
            };
            let flow = session.visit_transient_with_counts(capped, &mut inner, |first| {
                assert_eq!(first.time, 1e-11);
                Ok(Break(()))
            })?;
            assert_eq!(flow, Break(()));
            Err(SpicError::Analysis("consumer stopped".into()))
        })
        .unwrap_err();
    assert!(matches!(error, SpicError::Analysis(msg) if msg == "consumer stopped"));
    assert_eq!(outer.accepted, 1);
    assert!(outer.startup_at_minimum);
    assert_eq!((inner.attempted, inner.accepted), (1, 1));
    assert!(!inner.startup_at_minimum);
    assert_eq!(inner.estimate_solves, 0);
}

#[test]
fn reset_precedes_request_validation_and_cancellation_at_zero() {
    let (session, request) = coupled();
    let mut previous = TransientStepCounts::default();
    // A saved-window boundary clips the first interval below the minimum.
    let clipped = AnalysisRequest::TransientDeck {
        time_step: 20e-9,
        stop_time: 20e-9,
        start_time: 1e-11,
        max_step: None,
        uic: true,
    };
    let flow = session
        .visit_transient_with_counts(clipped, &mut previous, |sample| {
            assert_eq!(sample.time, 1e-11);
            Ok(Break(()))
        })
        .unwrap();
    assert_eq!(flow, Break(()));
    assert!(previous.startup_at_minimum);
    assert_eq!((previous.attempted, previous.accepted), (1, 1));
    assert_eq!(previous.estimate_solves, 0);

    for invalid in [
        AnalysisRequest::Infer,
        AnalysisRequest::OperatingPoint,
        AnalysisRequest::Transient {
            time_step: 1.,
            stop_time: 0.,
        },
    ] {
        let mut counts = previous;
        let original = session
            .visit_transient(invalid.clone(), |_| unreachable!())
            .unwrap_err();
        let error = session
            .visit_transient_with_counts(invalid, &mut counts, |_| unreachable!())
            .unwrap_err();
        assert_eq!(error.to_string(), original.to_string());
        assert_eq!(counts, TransientStepCounts::default());
    }
    let flow = session
        .visit_transient_with_counts(request, &mut previous, |sample| {
            assert_eq!(sample.time, 0.);
            Ok(Break(()))
        })
        .unwrap();
    assert_eq!(flow, Break(()));
    assert_eq!(previous, TransientStepCounts::default());
}

#[test]
fn a_failed_first_solve_at_the_floor_never_commits_startup() {
    // C1 / dt overflows on the initial trial and every smaller retry.
    let session = SimulationSession::from_netlist(
        "I1 0 out 1\nR1 out 0 1\nC1 out 0 1e308\nC2 aux 0 1\nR2 aux 0 100\n.tran .1 .1 UIC",
    )
    .unwrap();
    let request = AnalysisRequest::infer_from_specs(session.analyses());
    let mut counts = TransientStepCounts::default();
    let error = session
        .visit_transient_with_counts(request, &mut counts, |sample| {
            assert_eq!(sample.time, 0.);
            Ok(Continue(()))
        })
        .unwrap_err();
    assert!(
        error.to_string().contains("transient solve failed"),
        "{error}"
    );
    assert!(counts.attempted > 1);
    assert_eq!(counts.accepted, 0);
    assert_eq!(counts.startup_rejections, 0);
    assert!(!counts.startup_at_minimum);
}

#[test]
fn a_later_interval_below_the_minimum_does_not_change_the_startup_flag() {
    let session = SimulationSession::from_netlist(
        "V1 in 0 1\nC1 in 0 1n IC=1\nC2 in 0 1n IC=1\n.tran 1 1.0001 UIC",
    )
    .unwrap();
    let request = AnalysisRequest::infer_from_specs(session.analyses());
    let mut counts = TransientStepCounts::default();
    let mut times = Vec::new();
    let flow = session
        .visit_transient_with_counts(request, &mut counts, |sample| {
            times.push(sample.time);
            Ok(Continue(()))
        })
        .unwrap();
    assert_eq!(flow, Continue(()));
    assert_eq!(times, [0., 1., 1.0001]);
    assert_eq!(counts.estimate_solves, 2);
    assert!(!counts.startup_at_minimum);
}
