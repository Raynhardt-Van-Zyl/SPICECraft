use spice_core::{
    analysis::{TransientAnalysis, TransientStartup},
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    parser::{parse_netlist, parse_prepared_netlist},
    solver::IntegrationMethod,
    SpicError,
};
use std::ops::ControlFlow::{Break, Continue};

#[test]
fn deck_visits_match_collected_windows_and_keep_initial_currents() {
    for startup in ["", " UIC"] {
        for window in ["", " 0.3u 40n"] {
            let deck = format!(
                "V1 in 0 1\nR1 in out 1k\nLcoil out 0 1m IC=0.25m\n.TRAN 100n 1u{window}{startup}"
            );
            let data = parse_prepared_netlist(&deck).unwrap().without_source_text();
            let mut session = SimulationSession::from_prepared(data).unwrap();
            let req = AnalysisRequest::infer_from_specs(session.analyses());
            let RunOutput::Transient { result, .. } = session.run(req.clone()).unwrap() else {
                panic!("expected transient")
            };
            let mut count = 0;
            let first = if window.is_empty() { 0. } else { 0.3e-6 };
            let status = session
                .visit_transient(req, |sample| {
                    assert_eq!(sample.time, result.time_points[count]);
                    assert_eq!(sample.voltages, result.voltages[count].as_slice());
                    let i = sample.branch_currents["lcoil"];
                    // Source and inductor currents have opposite signs at the port.
                    assert!((i + sample.branch_currents["v1"]).abs() < 3e-12);
                    if count == 0 {
                        assert_eq!(sample.time, first);
                        if window.is_empty() {
                            let initial = if startup.is_empty() { 1e-3 } else { 0.25e-3 };
                            assert!((i - initial).abs() < 1e-12);
                        }
                    }
                    count += 1;
                    Ok(Continue(()))
                })
                .unwrap();
            assert_eq!(status, Continue(()));
            assert_eq!(count, result.time_points.len());
            assert_eq!(result.time_points.last(), Some(&1e-6));
        }
    }
}

#[test]
fn visits_euler_gear_and_trapezoidal_samples_without_changing_the_clock() {
    let circuit =
        parse_netlist("V1 in 0 PULSE(0 1 0.2u 0.1u 0.2u 0.3u 1u)\nR1 in out 1k\nC1 out 0 1n")
            .unwrap();
    for method in [
        IntegrationMethod::BackwardEuler,
        IntegrationMethod::Trapezoidal,
        IntegrationMethod::Gear,
    ] {
        let analysis = TransientAnalysis::new(1.5e-6, 1e-7).with_method(method);
        let expected = analysis.run(&circuit).unwrap();
        let mut count = 0;
        let status = analysis
            .visit_window(&circuit, 0., None, TransientStartup::Zero, |point| {
                assert_eq!(point.time, expected.time_points[count]);
                assert_eq!(point.voltages, expected.voltages[count].as_slice());
                assert_eq!(point.branch_currents.is_empty(), count == 0);
                count += 1;
                Ok(Continue(()))
            })
            .unwrap();
        assert_eq!(status, Continue(()));
        assert_eq!(count, expected.time_points.len());
    }
}

#[test]
fn cancelling_or_failing_a_callback_stops_before_a_later_invalid_drive() {
    let mut session =
        SimulationSession::from_netlist("B1 out 0 V={1/(2-TIME)}\nR1 out 0 1k").unwrap();
    let request = AnalysisRequest::TransientWindow {
        time_step: 1.,
        stop_time: 2.,
        start_time: 1.,
        max_step: Some(1.),
    };
    let baseline = session.run(request.clone()).unwrap_err().to_string();
    assert!(
        baseline.contains("B1") && baseline.contains("2e0"),
        "{baseline}"
    );
    for stop in [0, 1, 2] {
        let mut times = Vec::new();
        let result = session.visit_transient(request.clone(), |sample| {
            times.push(sample.time);
            match stop {
                0 => Ok(Break(())),
                1 => Err(SpicError::Solver("consumer failed".into())),
                _ => Ok(Continue(())),
            }
        });
        assert_eq!(times.first(), Some(&1.));
        if stop < 2 {
            assert_eq!(times.len(), 1);
        }
        match stop {
            0 => assert_eq!(result.unwrap(), Break(())),
            1 => assert!(matches!(result,Err(SpicError::Solver(s)) if s=="consumer failed")),
            _ => assert_eq!(result.unwrap_err().to_string(), baseline),
        }
    }
    assert_eq!(session.run(request).unwrap_err().to_string(), baseline);
}

#[test]
fn callback_only_sees_accepted_steps_after_a_switch_retry() {
    let circuit = parse_netlist(
        "V1 in 0 PWL(0 0 1 1)\nR1 in out 1\nC1 out 0 1\nS1 out 0 out 0 SM\n\
         .model SM SW RON=.01 ROFF=1e12 VT=.47",
    )
    .unwrap();
    let mut analysis = TransientAnalysis::new(1., 1.).with_method(IntegrationMethod::BackwardEuler);
    analysis.timestep_controller.reltol = 1.;
    analysis.timestep_controller.min_timestep = 0.5;
    let mut times = Vec::new();
    let status = analysis
        .visit_window(
            &circuit,
            0.,
            None,
            TransientStartup::OperatingPoint,
            |point| {
                times.push(point.time);
                Ok(Continue(()))
            },
        )
        .unwrap();
    assert_eq!(status, Continue(()));
    assert_eq!(times, [0., 0.5, 1.]);
}

#[test]
fn invalid_requests_and_empty_windows_fail_before_callbacks() {
    let session = SimulationSession::from_netlist("V1 in 0 1\nR1 in 0 1k").unwrap();
    for request in [
        AnalysisRequest::Infer,
        AnalysisRequest::OperatingPoint,
        AnalysisRequest::TransientWindow {
            time_step: 0.1,
            stop_time: 1.,
            start_time: 1.,
            max_step: None,
        },
    ] {
        assert!(session
            .visit_transient(request, |_| panic!("unexpected sample"))
            .is_err());
    }
    let result = session
        .visit_transient(
            AnalysisRequest::Transient {
                time_step: 1.,
                stop_time: 2.,
            },
            |point| {
                assert_eq!(point.time, 0.);
                assert!(point.branch_currents.is_empty());
                assert_eq!(point.voltages, [0.]);
                Ok(Break(()))
            },
        )
        .unwrap();
    assert_eq!(result, Break(()));
}
