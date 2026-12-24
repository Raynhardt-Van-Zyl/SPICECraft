use spice_core::{
    analysis::TransientAnalysis,
    circuit::{Circuit, Element, ElementState, ElementType},
    engine::{AnalysisRequest, SimulationSession},
    parser::parse_netlist,
    stamping::{ComplexEquationSystem, EquationSystem},
    SpicError,
};
use std::{any::Any, cell::Cell};

#[test]
fn transient_rc_trace_reaches_stop_and_tracks_the_step_response() {
    let circuit = parse_netlist("V1 in 0 5\nR1 in out 1k\nC1 out 0 1u\n").unwrap();
    let stop = 1.073e-3;
    let result = TransientAnalysis::new(stop, 1e-6).run(&circuit).unwrap();
    assert_eq!(result.time_points.last(), Some(&stop));
    assert_eq!(result.time_points.len(), result.voltages.len());
    assert!(result.time_points.windows(2).all(|pair| pair[0] < pair[1]));
    // A discharged 1 uF capacitor charged through 1 kOhm has tau = 1 ms.
    // Allow 1 mV for first-order time discretization at these step sizes.
    for (t, v) in result.node_voltage(circuit.get_node_index("out").unwrap()) {
        let expected = 5.0 * (1.0 - (-t / 1e-3).exp());
        assert!((v - expected).abs() < 1e-3, "t={t}: {v} vs {expected}");
    }
}

#[test]
fn invalid_times_and_controller_settings_are_rejected() {
    let circuit = Circuit::new("invalid times");
    for value in [0.0, -1.0, f64::INFINITY, f64::NEG_INFINITY, f64::NAN] {
        for (stop, step) in [(value, 1.0), (1.0, value)] {
            assert!(matches!(
                TransientAnalysis::new(stop, step).run(&circuit),
                Err(SpicError::Analysis(_))
            ));
        }
    }
    let mut analysis = TransientAnalysis::default();
    analysis.timestep_controller.shrink_factor = 1.0;
    assert!(analysis.run(&circuit).is_err());
    analysis.timestep_controller.shrink_factor = 0.5;
    analysis.timestep_controller.max_timestep = 0.0;
    assert!(analysis.run(&circuit).is_err());
}

#[test]
fn a_step_below_time_resolution_does_not_return_a_truncated_trace() {
    let circuit = parse_netlist("V1 in 0 1\nR1 in 0 1k\n").unwrap();
    let mut analysis = TransientAnalysis::new(2.0, 1.0);
    // The first voltage change asks for a step too small to advance past t=1.
    analysis.timestep_controller.min_timestep = 1e-20;
    analysis.timestep_controller.shrink_factor = 1e-18;
    let error = analysis.run(&circuit).unwrap_err();
    assert!(matches!(error, SpicError::Analysis(ref msg) if msg.contains("cannot advance")));
}

#[test]
fn transient_step_limit_is_an_error_instead_of_a_partial_trace() {
    let mut analysis = TransientAnalysis::new(100_001.0, 1.0);
    analysis.timestep_controller.max_timestep = 1.0;
    let error = analysis.run(&Circuit::new("fixed steps")).unwrap_err();
    assert!(matches!(error, SpicError::Analysis(ref msg) if msg.contains("step limit")));
}

#[test]
fn excessive_periodic_breakpoints_fail_before_entering_the_time_loop() {
    let mut session =
        SimulationSession::from_netlist("V1 in 0 PULSE(0 1 0 0 0 1u 2u)\nR1 in 0 1k\n").unwrap();
    let result = session.run(AnalysisRequest::Transient {
        time_step: 1e-3,
        stop_time: 1.0,
    });
    assert!(
        matches!(result, Err(SpicError::Analysis(ref msg)) if msg.contains("V1") && msg.contains("step limit"))
    );
}

#[test]
fn sub_femtosecond_pulse_edge_is_not_skipped_by_absolute_tolerance() {
    let circuit = parse_netlist("V1 in 0 PULSE(0 5 1e-16 0 0 2e-16 1e-14)\nR1 in 0 1k\n").unwrap();
    let result = TransientAnalysis::new(1e-15, 1e-15).run(&circuit).unwrap();
    // The sample before the edge still has the initial value.
    assert!(result.time_points[1] < 1e-16);
    assert!(result.voltages[1][0].abs() < 1e-9);
    assert_eq!(result.time_points[2], 1e-16);
    assert!((result.voltages[2][0] - 5.0).abs() < 1e-9);
    assert_eq!(result.time_points.last(), Some(&1e-15));
}

// Inject a step-dependent failure and bound the test itself if retries regress.
struct StepProbe {
    largest_valid_step: f64,
    attempts: Cell<usize>,
}

impl Element for StepProbe {
    fn element_type(&self) -> ElementType {
        ElementType::Resistor
    }
    fn get_nodes(&self) -> Vec<usize> {
        vec![1, 0]
    }
    fn get_name(&self) -> &str {
        "probe"
    }
    fn stamp_dc(&self, _: &mut EquationSystem) {}
    fn stamp_ac(&self, _: &mut ComplexEquationSystem, _: f64) {}
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn stamp_transient(&self, eq: &mut EquationSystem, dt: f64, state: &ElementState) {
        let count = self.attempts.get() + 1;
        assert!(count <= 33, "unbounded retries");
        self.attempts.set(count);
        eq.add_matrix(0, 0, 1.0);
        eq.add_rhs(
            0,
            if dt > self.largest_valid_step {
                f64::NAN
            } else {
                state.time
            },
        );
    }
}

fn probe_circuit(largest_valid_step: f64) -> Circuit {
    let mut circuit = Circuit::new("retry probe");
    circuit.get_or_create_node("out");
    circuit.add_element(Box::new(StepProbe {
        largest_valid_step,
        attempts: Cell::new(0),
    }));
    circuit
}

#[test]
fn retries_shrink_the_clipped_interval_without_retaining_failed_samples() {
    let analysis = TransientAnalysis::new(1.0, 10.0);
    let result = analysis.run(&probe_circuit(0.5)).unwrap();
    assert_eq!(result.time_points[1], 0.5);
    assert_eq!(result.time_points.last(), Some(&1.0));
    for (time, voltage) in result.node_voltage(1) {
        assert!((time - voltage).abs() < 1e-8);
    }
}

#[test]
fn repeated_solve_failure_stops_at_step_floor_or_retry_limit() {
    for (min_step, expected) in [(1.0, "0 retries"), (1e-20, "32 retries")] {
        let mut analysis = TransientAnalysis::new(1.0, 1.0);
        analysis.timestep_controller.min_timestep = min_step;
        let err = analysis.run(&probe_circuit(0.0)).unwrap_err();
        assert!(
            matches!(&err, SpicError::Solver(msg) if msg.contains(expected) && msg.contains("t=") && msg.contains("non-finite")),
            "{err}"
        );
    }
}

#[test]
fn decimal_steps_hit_a_grid_aligned_stop_without_a_tiny_last_step() {
    let circuit = Circuit::new("fixed decimal steps");
    for (stop, step, count) in [(1.0, 0.1, 10), (0.1, 1e-6, 100_000)] {
        let mut analysis = TransientAnalysis::new(stop, step);
        analysis.timestep_controller.min_timestep = step;
        analysis.timestep_controller.max_timestep = step;
        let trace = analysis.run(&circuit).unwrap();
        assert_eq!(trace.time_points.len(), count + 1);
        assert_eq!(trace.time_points.last(), Some(&stop));
        for (n, &time) in trace.time_points.iter().enumerate() {
            assert!((time - n as f64 * step).abs() <= f64::EPSILON * stop);
        }
    }
}

#[test]
fn rounding_at_a_boundary_preserves_distinct_source_events() {
    // 1.0 and its next representable successor are two real PWL knots.
    let circuit =
        parse_netlist("V1 in 0 PWL(0 0 1 0 1.0000000000000002 1 2 1)\nR1 in 0 1k\n").unwrap();
    let mut analysis = TransientAnalysis::new(2.0, 0.1);
    analysis.timestep_controller.min_timestep = 0.1;
    analysis.timestep_controller.max_timestep = 0.1;
    let trace = analysis.run(&circuit).unwrap();
    assert_eq!(trace.time_points[10], 1.0);
    assert_eq!(trace.time_points[11], 1.0_f64.next_up());
    assert_eq!(trace.voltages[10][0], 0.0);
    assert_eq!(trace.voltages[11][0], 1.0);
}

#[test]
fn a_flat_plateau_cannot_consume_the_next_ramp_in_one_step() {
    let circuit =
        parse_netlist("V1 in 0 PULSE(0 5 1m 100u 100u 1m 5m)\nR1 in out 1k\nC1 out 0 1u\n")
            .unwrap();
    let out = circuit.get_node_index("out").unwrap() - 1;
    let trace = TransientAnalysis::new(1.1e-3, 1e-6).run(&circuit).unwrap();
    let corner = trace.time_points.iter().position(|&t| t == 1e-3).unwrap();
    assert!(trace.time_points[corner + 1] - trace.time_points[corner] <= 1.000001e-6);

    // During a linear ramp with slope a, the response from zero is
    // a * (elapsed - tau * (1 - exp(-elapsed/tau))).
    for (&t, v) in trace.time_points[corner..]
        .iter()
        .zip(&trace.voltages[corner..])
    {
        let elapsed = t - 1e-3;
        let expected = 5.0 / 100e-6 * (elapsed + 1e-3 * (-elapsed / 1e-3).exp_m1());
        assert!(
            (v[out] - expected).abs() < 1e-6,
            "at {t}: {} vs {expected}",
            v[out]
        );
    }
}

#[test]
fn small_sines_are_resolved_even_when_the_initial_step_is_one_period() {
    use spice_core::engine::{compute_transient_measurement_value, TransientMeasurementKind};
    // Both inputs give a 1 µV peak at the measured node. Voltage changes
    // stay below the solver's absolute threshold throughout the simulation.
    for source in ["V1 in 0 SIN(0 1u 1k)", "I1 0 in SIN(0 1n 1k)"] {
        let circuit = parse_netlist(&format!("{source}\nR1 in 0 1k\n")).unwrap();
        let result = TransientAnalysis::new(5e-3, 1e-3).run(&circuit).unwrap();
        let values: Vec<_> = result.voltages.iter().map(|v| v[0]).collect();
        let rms = compute_transient_measurement_value(
            TransientMeasurementKind::Rms,
            &result.time_points,
            &values,
        )
        .unwrap();
        let expected = 1e-6 / 2.0f64.sqrt();
        assert!((rms / expected - 1.0).abs() < 1e-3, "{source}: rms={rms}");
    }
}

#[test]
fn a_delayed_sine_limits_the_step_only_after_its_start() {
    let circuit = parse_netlist("V1 in 0 SIN(0 1u 1Meg 1)\nR1 in 0 1k\n").unwrap();
    let trace = TransientAnalysis::new(1.000002, 0.1).run(&circuit).unwrap();
    let first = trace.time_points.iter().position(|&t| t == 1.0).unwrap();
    assert!(first < 10);
    assert!(trace.time_points[first..]
        .windows(2)
        .all(|w| w[1] - w[0] < 15e-9));
    assert!(trace.voltages.iter().any(|v| v[0] > 0.999e-6));
}

#[test]
fn inactive_sines_do_not_consume_the_step_budget() {
    let circuit = parse_netlist("V1 in 0 SIN(0 0 1G)\nV2 x 0 SIN(0 1 1G 2)\n").unwrap();
    let result = TransientAnalysis::new(1., 0.1).run(&circuit).unwrap();
    assert!(result.time_points.len() < 10);
    let active = parse_netlist("V1 in 0 SIN(0 1 1G)\n").unwrap();
    let error = TransientAnalysis::new(1., 0.1).run(&active).unwrap_err();
    assert!(
        matches!(error, SpicError::Analysis(ref msg) if msg.contains("step limit") && msg.contains("V1"))
    );
}
