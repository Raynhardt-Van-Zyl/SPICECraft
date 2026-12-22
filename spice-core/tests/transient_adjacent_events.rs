use spice_core::{
    analysis::{TransientAnalysis, TransientStartup},
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    parser::parse_netlist,
    SpicError,
};
use std::ops::ControlFlow;

#[test]
fn lowered_floor_resumes_at_the_first_representable_time_after_a_clipped_step() {
    // The interval ending at 1 is just half of the spacing *after* 1.
    // The voltage change asks the controller to halve it again.
    let mut session = SimulationSession::from_netlist(
        "V1 x 0 PWL(0 0 0.9999999999999999 0 1 1)\nR1 x 0 1k\n.tran 1 2",
    )
    .unwrap();
    let request = AnalysisRequest::infer_from_specs(session.analyses());
    let edge = 1.0_f64;
    for minimum in [None, Some(1e-16), Some(f64::from_bits(1)), Some(1.2e-16)] {
        session.set_transient_min_step(minimum).unwrap();
        let RunOutput::Transient { result, .. } = session.run(request.clone()).unwrap() else {
            panic!("expected transient");
        };
        let next = if minimum.is_some() {
            edge.next_up()
        } else {
            1.001
        };
        assert_eq!(result.time_points[..4], [0., edge.next_down(), edge, next]);
        assert_eq!(result.voltages[1][0], 0.);
        assert_eq!(result.voltages[2][0], 1.);
        assert_eq!(result.voltages[3][0], 1.);
        assert!(result.time_points.windows(2).all(|w| w[0] < w[1]));
        assert_eq!(result.time_points.last(), Some(&2.));
    }
}

#[test]
fn adjacent_knots_on_both_sides_of_a_saved_window_and_stop_remain_distinct() {
    let edge = 1.0_f64;
    let next = edge.next_up();
    let stop = next.next_up();
    let circuit = parse_netlist(&format!(
        "V1 x 0 PWL(0 0 {} 0 {edge} 1 {next} 2 {stop} 3)\nR1 x 0 1k",
        edge.next_down()
    ))
    .unwrap();
    let mut analysis = TransientAnalysis::new(stop, 1.);
    analysis.timestep_controller.min_timestep = f64::from_bits(1);
    let result = analysis.run_window(&circuit, edge, Some(1.)).unwrap();
    assert_eq!(result.time_points, [edge, next, stop]);
    assert_eq!(result.node_voltage(1), [(edge, 1.), (next, 2.), (stop, 3.)]);
}

#[test]
fn a_delayed_sine_below_clock_resolution_fails_only_when_advancing_past_the_boundary() {
    // The sine bound at 1 s is about 0.64 of the spacing. Adding
    // that to 1 would round *up* past the bound.
    let circuit = parse_netlist(
        "V1 x 0 PWL(0 0 0.9999999999999999 0 1 1)\nV2 y 0 SIN(0 1 1e14 1)\nR1 x 0 1k",
    )
    .unwrap();
    let mut analysis = TransientAnalysis::new(1.0_f64.next_up(), 1.);
    analysis.timestep_controller.min_timestep = 1.2e-16;
    let flow = analysis
        .visit_window(&circuit, 1., None, TransientStartup::Zero, |point| {
            assert_eq!(point.time, 1.);
            Ok(ControlFlow::Break(()))
        })
        .unwrap();
    assert_eq!(flow, ControlFlow::Break(()));
    assert!(matches!(
        analysis.run(&circuit),
        Err(SpicError::Analysis(message)) if message.contains("cannot advance time")
    ));
}
