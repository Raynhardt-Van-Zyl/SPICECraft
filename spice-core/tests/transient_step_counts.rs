use spice_core::{
    analysis::{
        TransientAnalysis,
        TransientStartup::{OperatingPoint, UseInitialConditions as Uic},
        TransientStepCounts,
    },
    parser::parse_netlist,
    solver::IntegrationMethod::BackwardEuler,
    SpicError,
};
use std::ops::ControlFlow::{Break, Continue};

const RING: &str = "Vin in 0 1\nR1 in mid 200\nL1 mid out 1m\nC1 out 0 1n";

#[test]
fn counts_hidden_intervals_and_resets_before_validation() {
    let circuit = parse_netlist("V1 out 0 1").unwrap();
    let mut analysis = TransientAnalysis::new(4., 1.);
    analysis.timestep_controller.grow_factor = 1.;
    let mut counts = TransientStepCounts::default();
    let mut times = Vec::new();
    let stopped = analysis
        .visit_window_with_counts(&circuit, 3., Some(1.), OperatingPoint, &mut counts, |p| {
            times.push(p.time);
            Ok(Break(()))
        })
        .unwrap();
    assert_eq!(stopped, Break(()));
    assert_eq!(times, [3.]);
    assert_eq!((counts.attempted, counts.accepted), (3, 3));
    assert_eq!(counts.rejected(), 0);
    assert_eq!(counts.estimate_solves, 0);
    assert!(analysis
        .visit_window_with_counts(&circuit, -1., None, Uic, &mut counts, |_| unreachable!())
        .is_err());
    assert_eq!(counts, TransientStepCounts::default());
}

#[test]
fn private_solves_are_separate_from_attempted_intervals() {
    let circuit = parse_netlist(RING).unwrap();
    let mut analysis = TransientAnalysis::new(12e-6, 1e-6);
    let mut counts = TransientStepCounts::default();
    let mut times = Vec::new();
    let error = analysis
        .visit_window_with_counts(&circuit, 0., None, Uic, &mut counts, |p| {
            times.push(p.time);
            if p.time > 0. {
                return Err(SpicError::Analysis("consumer failed".into()));
            }
            Ok(Continue(()))
        })
        .unwrap_err();
    assert!(matches!(error, SpicError::Analysis(msg) if msg == "consumer failed"));
    assert_eq!(times, [0., 1e-6 / 512.]);
    assert_eq!(
        (counts.attempted, counts.accepted, counts.rejected()),
        (10, 1, 9)
    );
    assert_eq!(counts.startup_rejections, 9);
    assert_eq!(counts.estimate_solves, 20);
    assert_eq!(counts.unavailable_estimates, 0);

    analysis.timestep_controller.shrink_factor = 0.99;
    let failure = analysis
        .visit_window_with_counts(&circuit, 0., None, Uic, &mut counts, |_| Ok(Continue(())));
    assert!(failure.unwrap_err().to_string().contains("32 retries"));
    assert_eq!(
        (counts.attempted, counts.accepted, counts.rejected()),
        (33, 0, 33)
    );
    assert_eq!(counts.startup_rejections, 33);
    assert_eq!(counts.estimate_solves, 66);
}

#[test]
fn a_switch_solver_retry_is_not_a_startup_rejection() {
    let circuit = parse_netlist(
        "V1 in 0 PWL(0 0 1 1)\nR1 in out 1\nC1 out 0 1\nS1 out 0 out 0 SM\n.model SM SW RON=.01 ROFF=1e12 VT=.47",
    ).unwrap();
    let mut analysis = TransientAnalysis::new(1., 1.).with_method(BackwardEuler);
    analysis.timestep_controller.reltol = 1.;
    analysis.timestep_controller.min_timestep = 0.5;
    let mut counts = TransientStepCounts::default();
    let status = analysis
        .visit_window_with_counts(&circuit, 0., None, OperatingPoint, &mut counts, |_| {
            Ok(Continue(()))
        })
        .unwrap();
    assert_eq!(status, Continue(()));
    assert_eq!(
        (counts.attempted, counts.accepted, counts.rejected()),
        (3, 2, 1)
    );
    assert_eq!(counts.startup_rejections, 0);
    assert_eq!(counts.estimate_solves, 0);
}

#[test]
fn a_failed_estimate_does_not_count_as_a_failed_step() {
    let circuit =
        parse_netlist("I1 0 out 1\nR1 out 0 1\nC1 out 0 1e308\nC2 aux 0 1\nR2 aux 0 100").unwrap();
    let analysis = TransientAnalysis::new(1., 1.);
    let mut counts = TransientStepCounts::default();
    let status = analysis
        .visit_window_with_counts(&circuit, 0., None, Uic, &mut counts, |_| Ok(Continue(())))
        .unwrap();
    assert_eq!(status, Continue(()));
    assert_eq!(
        (counts.attempted, counts.accepted, counts.rejected()),
        (1, 1, 0)
    );
    assert_eq!(counts.estimate_solves, 1);
    assert_eq!(counts.unavailable_estimates, 1);
}
