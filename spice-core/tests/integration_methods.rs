use spice_core::{
    analysis::TransientAnalysis,
    circuit::{Element, ElementState, ElementType},
    parser::parse_netlist,
    solver::IntegrationMethod,
    stamping::{ComplexEquationSystem, EquationSystem},
};
use std::any::Any;

// Every fixture reduces to dx/dt = 1 - x, x(0) = 0. Backward Euler startup
// over 1 s gives x(1) = 1/2. Subsequent step sizes are 1/2 s and 3/4 s.
// The variable-step Gear derivatives are 8/3 x2 - 3 x1 + 1/3 x0 and
// 32/15 x3 - 10/3 x2 + 6/5 x1. The last column only applies to the retry test.
const METHODS: [(IntegrationMethod, f64, f64); 3] = [
    (IntegrationMethod::BackwardEuler, 2.0 / 3.0, 17.0 / 21.0),
    (IntegrationMethod::Trapezoidal, 7.0 / 10.0, 19.0 / 22.0),
    (IntegrationMethod::Gear, 15.0 / 22.0, 441.0 / 517.0),
];

fn analysis(method: IntegrationMethod, stop: f64) -> TransientAnalysis {
    let mut analysis = TransientAnalysis::new(stop, 1.0).with_method(method);
    // Let only the stop time or a failed solve shorten a step. A successful
    // retry can grow by the default factor of 1.5.
    analysis.timestep_controller.max_timestep = 1.0;
    analysis.timestep_controller.reltol = 100.0;
    analysis
}

fn check(method: IntegrationMethod, actual: f64, expected: f64) {
    // Allow for the 1 pS shunt at each node.
    assert!(
        (actual - expected).abs() < 1e-10,
        "{method:?}: {actual} vs {expected}"
    );
}

#[test]
fn changing_step_size_preserves_two_terminal_rc_and_rl_history() {
    for (c_pins, l_pins) in [("rc ref", "rl ref"), ("ref rc", "ref rl")] {
        let circuit = parse_netlist(&format!(
            "Vin in 0 3\nVref ref 0 2\nR1 in rc 1\nC1 {c_pins} 1\nR2 in rl 1\nL1 {l_pins} 1\n"
        ))
        .unwrap();
        let rc = circuit.get_node_index("rc").unwrap() - 1;
        let rl = circuit.get_node_index("rl").unwrap() - 1;
        for (method, x2, _) in METHODS {
            let trace = analysis(method, 1.5).run(&circuit).unwrap();
            assert_eq!(trace.time_points, [0.0, 1.0, 1.5]);
            for (voltages, x) in trace.voltages[1..].iter().zip([0.5, x2]) {
                // The capacitor voltage and the RL resistor drop both follow x.
                check(method, voltages[rc] - 2.0, x);
                check(method, 3.0 - voltages[rl], x);
            }
        }
    }
}

#[test]
fn coupled_branches_use_the_same_derivative_and_history_as_the_windings() {
    // M = 0.5 sqrt(1 * 4) = 1 H. Eliminating the driven primary gives
    // Vs = M/Lp * Vp + (Ls - M²/Lp) dIs/dt = 1 + 3 dIs/dt.
    // With the 3 ohm load, Is = -Vs/3, so Vs satisfies the same ODE.
    let circuit =
        parse_netlist("Vin p 0 1\nK1 lpri lsec 0.5\nLpri p 0 1\nLsec s 0 4\nRload s 0 3\n")
            .unwrap();
    let secondary = circuit.get_node_index("s").unwrap() - 1;
    for (method, x2, _) in METHODS {
        let trace = analysis(method, 1.5).run(&circuit).unwrap();
        assert_eq!(trace.time_points, [0.0, 1.0, 1.5]);
        check(method, trace.voltages[1][secondary], 0.5);
        check(method, trace.voltages[2][secondary], x2);
    }
}

#[test]
fn gear_restarts_on_excessive_step_growth_then_resumes_second_order() {
    let circuit = parse_netlist("Vin in 0 1\nR1 in rc 1\nC1 rc 0 1\n").unwrap();
    let rc = circuit.get_node_index("rc").unwrap() - 1;
    let mut run = analysis(IntegrationMethod::Gear, 2.25);
    run.time_step = 0.25;
    run.timestep_controller.grow_factor = 4.0;
    let trace = run.run(&circuit).unwrap();
    assert_eq!(trace.time_points, [0.0, 0.25, 1.25, 2.25]);
    // Euler startup gives 1/5, then Euler at the unsafe ratio 4 gives 3/5.
    // Equal steps now allow BDF2: (1 + 2 * 3/5 - 1/2 * 1/5) / (1 + 3/2).
    for (row, expected) in trace.voltages[1..].iter().zip([0.2, 0.6, 0.84]) {
        check(run.method, row[rc], expected);
    }
}

// Force the second attempted step to fail after the passive stamps.
struct RejectSecondStep;

impl Element for RejectSecondStep {
    fn element_type(&self) -> ElementType {
        ElementType::Resistor
    }
    fn get_name(&self) -> &str {
        "probe"
    }
    fn get_nodes(&self) -> Vec<usize> {
        vec![1, 0]
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn stamp_dc(&self, _: &mut EquationSystem) {}
    fn stamp_ac(&self, _: &mut ComplexEquationSystem, _: f64) {}
    fn stamp_transient(&self, eq: &mut EquationSystem, dt: f64, state: &ElementState) {
        if state.time == 2.0 && dt == 1.0 {
            eq.add_rhs(0, f64::NAN);
        }
    }
}

#[test]
fn retry_and_regrowth_use_only_accepted_history() {
    let mut circuit =
        parse_netlist("Vin in 0 1\nR1 in rc 1\nC1 rc 0 1\nR2 in rl 1\nL1 rl 0 1\n").unwrap();
    circuit.add_element(Box::new(RejectSecondStep));
    let rc = circuit.get_node_index("rc").unwrap() - 1;
    let rl = circuit.get_node_index("rl").unwrap() - 1;
    for (method, x2, x3) in METHODS {
        let trace = analysis(method, 2.25).run(&circuit).unwrap();
        assert_eq!(trace.time_points, [0.0, 1.0, 1.5, 2.25]);
        for (voltages, x) in trace.voltages[1..].iter().zip([0.5, x2, x3]) {
            check(method, voltages[rc], x);
            check(method, 1.0 - voltages[rl], x);
        }
    }
}

#[test]
fn charging_error_converges_at_the_expected_order() {
    let circuit = parse_netlist("Vin in 0 1\nR1 in rc 1\nC1 rc 0 1\n").unwrap();
    let rc = circuit.get_node_index("rc").unwrap() - 1;
    let exact = 1.0 - (-1.0_f64).exp();
    for (method, _, _) in METHODS {
        let error = |h| {
            let mut run = TransientAnalysis::new(1.0, h).with_method(method);
            run.timestep_controller.min_timestep = h;
            run.timestep_controller.max_timestep = h;
            let trace = run.run(&circuit).unwrap();
            (trace.voltages.last().unwrap()[rc] - exact).abs()
        };
        let ratio = error(1.0 / 32.0) / error(1.0 / 64.0);
        let expected = if method == IntegrationMethod::BackwardEuler {
            2.0
        } else {
            4.0
        };
        assert!(
            (ratio - expected).abs() < 0.15,
            "{method:?} error ratio {ratio}"
        );
    }
}

#[test]
fn gear_differentiates_polynomials_through_its_order_with_short_history() {
    use spice_core::solver::Gear;
    for order in 1..=6 {
        let gear = Gear::new(order);
        assert_eq!(gear.coefficients(0.125).len(), order + 1);
        assert_eq!(gear.integrate(&[], 0.125), 0.0);
        assert_eq!(gear.integrate(&[42.0], 0.125), 0.0);
        for available in 1..=order {
            for degree in 0..=available {
                let samples: Vec<_> = (0..=available)
                    .map(|i| (-(i as f64) * 0.125).powi(degree as i32))
                    .collect();
                let derivative = gear.integrate(&samples, 0.125);
                let expected = if degree == 1 { 1.0 } else { 0.0 };
                assert!(
                    (derivative - expected).abs() < 1e-12,
                    "Gear {order}, {available} steps, degree {degree}: {derivative}"
                );
            }
        }
    }
}
