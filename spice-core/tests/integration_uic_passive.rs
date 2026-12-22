use spice_core::{
    analysis::{TransientAnalysis, TransientStartup},
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    parser::parse_netlist,
    solver::IntegrationMethod,
};

const RC: &str = "V1 in 0 1\nR1 in out 1k\nC1 out 0 1n";
const RL: &str = "V1 in 0 1\nL1 in out 1m\nR1 out 0 1k";
const TAU: f64 = 1e-6;

fn trace(circuit: &str, args: &str) -> Vec<(f64, f64)> {
    let mut session =
        SimulationSession::from_netlist(&format!("{circuit}\n.TRAN {args} UIC\n")).unwrap();
    let RunOutput::Transient { result, .. } = session.run(AnalysisRequest::Infer).unwrap() else {
        panic!("expected transient output")
    };
    result.node_voltage(session.circuit().get_node_index("out").unwrap())
}

#[test]
fn coarse_startup_resolves_charging_and_signed_discharge() {
    // A single 1 µs Euler step would give 0.5 V in all four cases.
    for (circuit, initial, target) in [
        (RC, 0., 1.),
        (RL, 0., 1.),
        ("R1 out 0 1k\nC1 0 out 1n IC=-1", 1., 0.),
        ("R1 out 0 1k\nL1 out 0 1m IC=-1m", 1., 0.),
    ] {
        let samples = trace(circuit, "1u 10u");
        assert_eq!(samples[0].0, 0.);
        assert!(samples[1].0 <= 1.001e-9);
        assert_eq!(samples.last().unwrap().0, 10e-6);
        for (t, actual) in samples {
            let expected = target + (initial - target) * (-t / TAU).exp();
            assert!(
                (actual - expected).abs() < 1e-5,
                "{circuit} at {t}: {actual} vs {expected}"
            );
        }
    }
}

#[test]
fn small_signal_with_a_floating_capacitor_resolves_the_resistance_between_both_pins() {
    // At 77 °C the parallel pair is 500 Ω. The return adds another
    // 500 Ω, giving τ = 1 µs. The final voltage is below the error floor.
    let circuit = "I1 ref out 1n\nR1 out 0 500 TC=0.02\nR2 out 0 1k\n\
                   R3 ref 0 500\nC1 out ref 1n\n.TEMP 77";
    let samples = trace(circuit, "1u 20u 1u");
    assert_eq!(samples[0].0, TAU);
    for (t, actual) in samples {
        let expected = 0.5e-6 * (1. - (-t / TAU).exp());
        assert!(
            (actual - expected).abs() < 3e-11,
            "{t}: {actual} vs {expected}"
        );
    }
}

#[test]
fn method_selection_fixed_grid_and_explicit_tmax_keep_their_equations() {
    let circuit = parse_netlist(RC).unwrap();
    let out = circuit.get_node_index("out").unwrap() - 1;
    for (method, second) in [
        (IntegrationMethod::BackwardEuler, 0.75),
        (IntegrationMethod::Trapezoidal, 5. / 6.),
        (IntegrationMethod::Gear, 0.8),
    ] {
        let mut run = TransientAnalysis::new(2. * TAU, TAU).with_method(method);
        let simulate = |run: &TransientAnalysis| {
            run.run_window_with_startup(&circuit, 0., None, TransientStartup::UseInitialConditions)
                .unwrap()
        };
        let adaptive = simulate(&run);
        for (t, v) in adaptive.node_voltage(out + 1) {
            assert!(
                (v - (1. - (-t / TAU).exp())).abs() < 2e-4,
                "{method:?} at {t}: {v}"
            );
        }
        run.timestep_controller.min_timestep = TAU;
        run.timestep_controller.max_timestep = TAU;
        let fixed = simulate(&run);
        assert_eq!(fixed.time_points, [0., TAU, 2. * TAU]);
        assert!((fixed.voltages[1][out] - 0.5).abs() < 1e-8);
        assert!((fixed.voltages[2][out] - second).abs() < 1e-8);
    }
    let samples = trace(RL, "1u 2u 0 250n");
    assert_eq!(samples[1].0, 250e-9);
    assert!((samples[1].1 - 0.2).abs() < 1e-8);
}

#[test]
fn settlement_releases_the_bound_and_skips_an_already_charged_port() {
    // A permanent sqrt(reltol)·τ bound would exceed the 100k step budget.
    let active = trace(RC, "1u 10m");
    assert!(active.len() < 5_000);
    assert_eq!(active.last().unwrap().0, 10e-3);
    assert!((active.last().unwrap().1 - 1.).abs() < 2e-6);
    let settled = trace(&format!("{RC} IC=1"), "1u 10m");
    assert_eq!(settled[1].0, TAU);
    assert!(settled.len() < 150);
}

#[test]
fn constrained_and_ungrounded_ports_keep_the_requested_first_step() {
    for circuit in [
        "V1 out 0 1\nR1 out 0 1k\nC1 out 0 1n IC=1",
        "V1 out 0 1\nR1 out 0 1k\nL1 out 0 1m",
        "I1 ref out 1m\nR1 out ref 1k\nC1 out ref 1n",
        "I1 0 out 1m\nC1 out 0 1n",
    ] {
        let samples = trace(circuit, "1u 2u");
        assert_eq!(samples[1].0, TAU, "{circuit}");
        assert!(samples.iter().all(|(_, x)| x.is_finite()));
    }
}

#[test]
fn overflowing_companion_bound_keeps_a_representable_coarse_step() {
    // With τ = 1 s a 1 ms startup can make (2C/h) · V overflow.
    // The original one-second Euler interval has a finite solution.
    let samples = trace("I1 0 out 1e306\nR1 out 0 1\nC1 out 0 1", "1 2");
    assert_eq!(samples[1].0, 1.);
    assert!((samples[1].1 / 1e306 - 0.5).abs() < 1e-10);
}

#[test]
fn resistor_view_of_a_custom_load_does_not_enable_probes_or_change_startup() {
    use spice_core::{
        circuit::{elements::Resistor, Element, ElementState, ElementType},
        stamping::{ComplexEquationSystem, EquationSystem},
    };
    use std::{any::Any, cell::Cell, rc::Rc};

    struct CustomLoad {
        model: Resistor,
        probes: Rc<Cell<usize>>,
        trials: Rc<Cell<usize>>,
    }

    impl Element for CustomLoad {
        fn element_type(&self) -> ElementType {
            ElementType::Resistor
        }
        fn get_nodes(&self) -> Vec<usize> {
            self.model.get_nodes()
        }
        fn get_name(&self) -> &str {
            self.model.get_name()
        }
        fn as_any(&self) -> &dyn Any {
            &self.model
        }
        fn stamp_dc(&self, eq: &mut EquationSystem) {
            self.probes.set(self.probes.get() + 1);
            self.model.stamp_dc(eq);
        }
        fn stamp_operating_point(&self, eq: &mut EquationSystem, _: &ElementState, _: usize) {
            self.model.stamp_dc(eq);
        }
        fn stamp_ac(&self, eq: &mut ComplexEquationSystem, omega: f64) {
            self.model.stamp_ac(eq, omega);
        }
        fn stamp_transient(&self, eq: &mut EquationSystem, _: f64, _: &ElementState) {
            self.trials.set(self.trials.get() + 1);
            // The device doubles its conductance after the initial solve.
            self.model.stamp_dc(eq);
            self.model.stamp_dc(eq);
        }
    }

    for capacitors in ["C1 out 0 1n", "C1 out 0 0.5n\nC2 out 0 0.5n"] {
        let trials = Rc::new(Cell::new(0));
        let mut circuit = parse_netlist(&format!("I1 0 out 1m\n{capacitors}")).unwrap();
        let out = circuit.get_node_index("out").unwrap();
        let probes = Rc::new(Cell::new(0));
        circuit.add_element(Box::new(CustomLoad {
            model: Resistor::new("Rcustom", out, 0, 1e3),
            probes: Rc::clone(&probes),
            trials: Rc::clone(&trials),
        }));
        let result = TransientAnalysis::new(TAU, TAU)
            .run_window_with_startup(&circuit, 0., None, TransientStartup::UseInitialConditions)
            .unwrap();
        assert_eq!(probes.get(), 0);
        assert_eq!(trials.get(), 1);
        assert_eq!(result.time_points, [0., TAU]);
        // Euler adds C/h = 1 mS to the custom load's 2 mS.
        assert!((result.voltages[1][out - 1] - 1. / 3.).abs() < 1e-9);
    }
}
