use std::{any::Any, cell::RefCell};

use spice_core::{
    analysis::{DCAnalysis, MonteCarloAnalysis, SensitivityAnalysis, WorstCaseAnalysis},
    circuit::{
        elements::{Capacitor, Inductor},
        Circuit, Element, ElementState, ElementType,
    },
    parser::parse_netlist,
    stamping::{ComplexEquationSystem, EquationSystem},
    SpicError,
};

const DIVIDER: &str = ".TITLE 10 V divider\nV1 in 0 10\nRUP in out 1k\nRDOWN out 0 1k\n";

fn near(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() < tolerance,
        "expected {expected}, got {actual}"
    );
}

fn element_values(circuit: &Circuit) -> Vec<f64> {
    circuit
        .elements()
        .iter()
        .map(|element| element.get_value())
        .collect()
}

#[test]
fn dc_sensitivity_matches_the_analytic_divider_derivatives() {
    let mut circuit = parse_netlist(DIVIDER).unwrap();
    let result = SensitivityAnalysis::new().run(&mut circuit, "out").unwrap();

    // V(out) = 10 * RDOWN / (RUP + RDOWN). The two resistor derivatives
    // have opposite signs and magnitude 10 * 1000 / 2000² V/Ω at nominal values.
    near(result.output_voltage, 5.0, 1e-8);
    for (name, sign) in [("RUP", -1.0), ("RDOWN", 1.0)] {
        let sensitivity = result
            .sensitivities
            .iter()
            .find(|sensitivity| sensitivity.element_name == name)
            .unwrap();
        near(sensitivity.sensitivity, sign * 0.0025, 1e-9);
        near(sensitivity.normalized_sensitivity, sign * 0.5, 1e-7);
    }
    assert_eq!(element_values(&circuit), [10.0, 1_000.0, 1_000.0]);
    let out = circuit.get_node_index("out").unwrap();
    near(DCAnalysis::new().run(&circuit).unwrap()[out - 1], 5.0, 1e-8);
}

#[test]
fn capacitor_and_inductor_stamps_use_updated_nominal_values() {
    let mut capacitor = Capacitor::new("C1", 1, 0, 1e-6);
    let mut inductor = Inductor::new("L1", 1, 0, 1e-3);
    capacitor.set_value(2e-6);
    inductor.set_value(3e-3);

    let mut equations = ComplexEquationSystem::new(1);
    capacitor.stamp_ac(&mut equations, 10.0);
    inductor.stamp_ac(&mut equations, 10.0);

    near(equations.matrix_entries[&(0, 0)].im, 2e-5, 1e-12);
    let branch = equations.branch_current_index("L1").unwrap();
    near(equations.matrix_entries[&(branch, branch)].im, -3e-2, 1e-12);
}

#[test]
fn worst_case_trials_use_passive_values_and_restore_the_divider() {
    let mut circuit = parse_netlist(DIVIDER).unwrap();
    let result = WorstCaseAnalysis::new()
        .with_tolerance(0.2)
        .run(&mut circuit, "out")
        .unwrap();

    // Raising RUP or lowering RDOWN lowers the output. The values belong to
    // the returned sets: 8 V * 0.8 / 2 and 12 V * 1.2 / 2.
    assert_eq!(result.best_case["RUP"], 1200.0);
    assert_eq!(result.best_case["RDOWN"], 800.0);
    assert_eq!(result.worst_case["RUP"], 800.0);
    assert_eq!(result.worst_case["RDOWN"], 1200.0);
    near(result.best_value, 3.2, 1e-8);
    near(result.worst_value, 7.2, 1e-8);
    assert_eq!(element_values(&circuit), [10.0, 1_000.0, 1_000.0]);
}

#[test]
fn a_random_seed_repeats_its_trials() {
    let mut circuit = parse_netlist(DIVIDER).unwrap();
    let study = MonteCarloAnalysis::new().with_runs(50).with_tolerance(0.2);
    let first = study
        .run_with_random_seed(&mut circuit, "out", Some(5.))
        .unwrap();
    let again = study
        .run_seeded(&mut circuit, "out", Some(5.), first.seed)
        .unwrap();
    assert_eq!(first, again);
    let other = study
        .run_with_random_seed(&mut circuit, "out", Some(5.))
        .unwrap();
    assert_ne!(first.seed, other.seed);
    assert_ne!(first.voltages, other.voltages);
    assert_eq!(element_values(&circuit), [10.0, 1_000.0, 1_000.0]);

    // Linked draws of both resistors would leave the ratio at one half.
    let deck = ".TITLE Divider\nV1 in 0 10\nR1 in out 1k\nR2 out 0 1k\n";
    let mut circuit = parse_netlist(deck).unwrap();
    let result = MonteCarloAnalysis::new()
        .with_runs(4000)
        .with_tolerance(0.1);
    let another = result.run(&mut circuit, "out", None).unwrap();
    let result = result.run(&mut circuit, "out", None).unwrap();
    assert_ne!(another.mean, result.mean);
    // Each uniform value has a relative deviation of 0.1 / sqrt(3). The source
    // counts fully and each resistor by one half: sqrt(1 + 1/4 + 1/4) * 5 V.
    let expected = 5. * 0.1 / 3_f64.sqrt() * 1.5_f64.sqrt();
    near(result.std_dev, expected, 0.03);
    near(result.mean, 5., 0.04);
}

#[test]
fn invalid_passive_trials_return_errors_without_leaving_trial_values() {
    let cases = [
        (1e308, 0.9, "non-finite trial value for element 'R1'"),
        (1e3, 1.0, "zero trial resistance for element 'R1'"),
    ];
    for (resistance, tolerance, message) in cases {
        let mut circuit = parse_netlist(&format!(
            ".TITLE Invalid resistor trial\nI1 0 out 1m\nR1 out 0 {resistance:e}\n"
        ))
        .unwrap();
        let error = WorstCaseAnalysis::new()
            .with_tolerance(tolerance)
            .run(&mut circuit, "out")
            .unwrap_err();
        assert!(error.to_string().contains(message), "{error}");
        assert_eq!(element_values(&circuit), [1e-3, resistance]);
    }
}

#[test]
fn zero_resistance_is_refused_even_if_its_terminals_face_ground() {
    let mut circuit = parse_netlist(".TITLE Grounded resistor\nV1 out 0 2\nR1 0 0 1k\n").unwrap();
    let error = WorstCaseAnalysis::new()
        .with_tolerance(1.0)
        .run(&mut circuit, "out")
        .unwrap_err();
    assert!(
        matches!(error, SpicError::Analysis(message) if message.contains("zero trial resistance for element 'R1'"))
    );
    assert_eq!(element_values(&circuit), [2.0, 1e3]);
}

#[test]
fn native_passives_reject_negative_trials_and_restore_nominal_values() {
    for (netlist, name) in [
        ("I1 0 out 1m\nR1 out 0 1k", "R1"),
        ("V1 out 0 2\nC1 out 0 1u", "C1"),
        ("I1 0 out 1m\nL1 out 0 1m", "L1"),
    ] {
        let mut circuit = parse_netlist(&format!(".TITLE Passive trials\n{netlist}\n")).unwrap();
        let nominal = element_values(&circuit);
        let error = WorstCaseAnalysis::new()
            .with_tolerance(1.5)
            .run(&mut circuit, "out")
            .unwrap_err();
        let expected = match name {
            "R1" => "trial value reverses the sign of resistor 'R1'".to_owned(),
            _ => format!("negative trial value for passive element '{name}'"),
        };
        assert!(matches!(error, SpicError::Analysis(message) if message == expected));
        assert_eq!(element_values(&circuit), nominal);

        // Zero capacitance and zero inductance still stamp finite DC equations.
        if name != "R1" {
            let result = WorstCaseAnalysis::new()
                .with_tolerance(1.0)
                .run(&mut circuit, "out")
                .unwrap();
            assert_eq!(result.best_case[name], 0.0);
            assert_eq!(element_values(&circuit), nominal);
        }
    }

    let mut source = parse_netlist(".TITLE Signed source trials\nV1 out 0 2\n").unwrap();
    let result = WorstCaseAnalysis::new()
        .with_tolerance(1.5)
        .run(&mut source, "out")
        .unwrap();
    near(result.best_value, -1.0, 1e-12);
    near(result.worst_value, 5.0, 1e-12);
    assert_eq!(element_values(&source), [2.0]);
}

#[test]
fn ordinary_trials_recover_the_verified_solution_after_factorization_overflows() {
    let mut circuit = parse_netlist(
        ".TITLE Ordinary VCCS trials with wide coefficients\n\
         G1 x 0 x 0 1e308\n\
         G2 x 0 y 0 1e308\n\
         G3 y 0 x 0 1e308\n\
         G4 y 0 y 0 -1e308\n\
         I1 0 x 1e308\n",
    )
    .unwrap();
    let nominal = element_values(&circuit);

    // The equations reduce to x + y = 1 and x - y = 0. A finite LU result
    // after overflowing a pivot can still violate one of those equations.
    let monte_carlo = MonteCarloAnalysis::new()
        .with_runs(2)
        .with_tolerance(0.0)
        .run(&mut circuit, "x", Some(0.75))
        .unwrap();
    near(monte_carlo.mean, 0.5, 1e-12);
    assert_eq!(monte_carlo.yield_percent, 100.0);
    assert_eq!(element_values(&circuit), nominal);

    let worst_case = WorstCaseAnalysis::new()
        .with_tolerance(0.0)
        .run(&mut circuit, "x")
        .unwrap();
    near(worst_case.best_value, 0.5, 1e-12);
    near(worst_case.worst_value, 0.5, 1e-12);
    assert_eq!(element_values(&circuit), nominal);

    let sensitivity = SensitivityAnalysis::new().run(&mut circuit, "x").unwrap();
    near(sensitivity.output_voltage, 0.5, 1e-12);
    assert_eq!(element_values(&circuit), nominal);
}

#[test]
fn all_singular_statistical_trials_report_the_solver_error() {
    let mut circuit = parse_netlist(".TITLE Singular sources\nV1 out 0 6\nV2 out 0 2\n").unwrap();
    let monte_carlo = MonteCarloAnalysis::new()
        .with_runs(3)
        .run(&mut circuit, "out", None);
    assert!(matches!(monte_carlo, Err(SpicError::SingularMatrix)));
    assert_eq!(element_values(&circuit), [6.0, 2.0]);

    let worst_case = WorstCaseAnalysis::new().run(&mut circuit, "out");
    assert!(matches!(worst_case, Err(SpicError::SingularMatrix)));
    assert_eq!(element_values(&circuit), [6.0, 2.0]);
}

#[test]
fn statistical_runs_require_samples_and_an_existing_output_node() {
    let mut circuit = parse_netlist(DIVIDER).unwrap();
    let monte_carlo = MonteCarloAnalysis::new()
        .with_runs(0)
        .run(&mut circuit, "out", None)
        .unwrap_err();
    assert!(monte_carlo.to_string().contains("at least one run"));

    let monte_carlo = MonteCarloAnalysis::new().run(&mut circuit, "missing", None);
    assert!(matches!(monte_carlo, Err(SpicError::NodeNotFound(name)) if name == "missing"));
    let worst_case = WorstCaseAnalysis::new().run(&mut circuit, "missing");
    assert!(matches!(worst_case, Err(SpicError::NodeNotFound(name)) if name == "missing"));

    let mut empty = Circuit::new("empty");
    let error = WorstCaseAnalysis::new().run(&mut empty, "0").unwrap_err();
    assert!(error.to_string().contains("at least one circuit element"));
    assert_eq!(element_values(&circuit), [10.0, 1_000.0, 1_000.0]);
}

#[test]
fn statistical_ground_output_reports_zero_volts_for_valid_trials() {
    let mut circuit = parse_netlist(DIVIDER).unwrap();
    let monte_carlo = MonteCarloAnalysis::new()
        .with_runs(3)
        .run(&mut circuit, "0", Some(0.0))
        .unwrap();
    assert_eq!(monte_carlo.mean, 0.0);
    assert_eq!(monte_carlo.yield_percent, 100.0);
    assert_eq!(monte_carlo.histogram[0].count, 3);

    let worst_case = WorstCaseAnalysis::new().run(&mut circuit, "0").unwrap();
    assert_eq!(worst_case.best_value, 0.0);
    assert_eq!(worst_case.worst_value, 0.0);
    assert_eq!(element_values(&circuit), [10.0, 1_000.0, 1_000.0]);
}

#[test]
fn monte_carlo_mean_and_deviation_remain_finite_for_large_observations() {
    let mut circuit = parse_netlist(".TITLE Large output\nV1 out 0 1e308\n").unwrap();
    let result = MonteCarloAnalysis::new()
        .with_runs(2)
        .with_tolerance(0.0)
        .run(&mut circuit, "out", None)
        .unwrap();
    assert_eq!(result.mean, 1e308);
    assert_eq!(result.std_dev, 0.0);
    assert_eq!(result.histogram.len(), 1);
    assert_eq!(result.histogram[0].count, 2);
    assert_eq!(element_values(&circuit), [1e308]);
}

struct ValueProbe {
    node: usize,
    value: f64,
    observed_values: RefCell<Vec<f64>>,
    fail_on_stamp: usize,
    voltage_response: fn(f64) -> f64,
}

impl Element for ValueProbe {
    fn element_type(&self) -> ElementType {
        ElementType::Resistor
    }

    fn get_nodes(&self) -> Vec<usize> {
        vec![self.node, 0]
    }

    fn get_name(&self) -> &str {
        "RPROBE"
    }

    fn stamp_dc(&self, equations: &mut EquationSystem) {
        let mut observed = self.observed_values.borrow_mut();
        observed.push(self.value);
        let voltage = if observed.len() == self.fail_on_stamp {
            f64::NAN
        } else {
            (self.voltage_response)(self.value)
        };
        let row = self.node - 1;
        equations.add_matrix(row, row, 1.0);
        equations.add_rhs(row, voltage);
    }

    fn stamp_ac(&self, _equations: &mut ComplexEquationSystem, _omega: f64) {}

    fn stamp_transient(&self, _equations: &mut EquationSystem, _dt: f64, _state: &ElementState) {}

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn get_value(&self) -> f64 {
        self.value
    }

    fn set_value(&mut self, value: f64) {
        self.value = value;
    }
}

fn probe_circuit(fail_on_stamp: usize) -> Circuit {
    let mut circuit = Circuit::new("observable scalar perturbations");
    let node = circuit.get_or_create_node("out");
    circuit.add_element(Box::new(ValueProbe {
        node,
        value: 10.0,
        observed_values: RefCell::new(Vec::new()),
        fail_on_stamp,
        voltage_response: |value| value,
    }));
    circuit
}

fn observed_values(circuit: &Circuit) -> Vec<f64> {
    circuit.elements()[0]
        .as_any()
        .downcast_ref::<ValueProbe>()
        .unwrap()
        .observed_values
        .borrow()
        .clone()
}

#[test]
fn a_failed_sensitivity_perturbation_restores_nominal_value() {
    let mut circuit = probe_circuit(3);
    let error = SensitivityAnalysis::new()
        .run(&mut circuit, "out")
        .unwrap_err();
    assert!(matches!(error, SpicError::Solver(_)));

    let observed = observed_values(&circuit);
    assert_eq!(observed.len(), 3);
    assert_eq!(observed[0], 10.0);
    assert!(observed[1] > 10.0 && observed[2] < 10.0, "{observed:?}");
    assert_eq!(element_values(&circuit), [10.0]);
}

#[test]
fn sensitivity_propagates_an_invalid_extreme_behavioral_solution() {
    let mut circuit = parse_netlist(
        ".TITLE Perturbed solution overflow\n\
         V1 in 0 1.797692\n\
         B1 out 0 V={1e308*V(in)}\n",
    )
    .unwrap();
    let error = SensitivityAnalysis::new()
        .run(&mut circuit, "out")
        .unwrap_err();
    assert!(matches!(error, SpicError::Solver(_)), "{error}");
    assert_eq!(circuit.elements()[0].get_value(), 1.797692);
}

#[test]
fn finite_samples_that_overflow_the_sensitivity_are_rejected() {
    let mut circuit = Circuit::new("unrepresentable sensitivity");
    let node = circuit.get_or_create_node("out");
    circuit.add_element(Box::new(ValueProbe {
        node,
        value: 10.0,
        observed_values: RefCell::new(Vec::new()),
        fail_on_stamp: usize::MAX,
        voltage_response: |value| ((value - 10.0) * 1e308) * 10.0,
    }));

    let error = SensitivityAnalysis::new()
        .run(&mut circuit, "out")
        .unwrap_err();
    assert!(
        error.to_string().contains("non-finite sensitivity"),
        "{error}"
    );
    assert_eq!(observed_values(&circuit).len(), 3);
    assert_eq!(element_values(&circuit), [10.0]);
}

#[test]
fn a_failed_later_monte_carlo_sample_restores_the_circuit() {
    let mut circuit = probe_circuit(2);
    let error = MonteCarloAnalysis::new()
        .with_runs(3)
        .run(&mut circuit, "out", None)
        .unwrap_err();

    assert!(matches!(error, SpicError::Solver(_)));
    assert_eq!(observed_values(&circuit).len(), 2);
    assert_eq!(element_values(&circuit), [10.0]);
}

#[test]
fn monte_carlo_rejects_a_non_finite_draw_before_stamping() {
    let mut circuit = probe_circuit(usize::MAX);
    let error = MonteCarloAnalysis::new()
        .with_runs(1)
        .with_tolerance(f64::INFINITY)
        .run(&mut circuit, "out", None)
        .unwrap_err();

    assert!(
        error.to_string().contains("non-finite trial value"),
        "{error}"
    );
    assert!(observed_values(&circuit).is_empty());
    assert_eq!(element_values(&circuit), [10.0]);
}

#[test]
fn a_failed_later_worst_case_trial_restores_the_circuit() {
    let mut circuit = probe_circuit(2);
    let error = WorstCaseAnalysis::new()
        .with_tolerance(0.2)
        .run(&mut circuit, "out")
        .unwrap_err();

    assert!(matches!(error, SpicError::Solver(_)));
    assert_eq!(observed_values(&circuit), [8.0, 12.0]);
    assert_eq!(element_values(&circuit), [10.0]);

    // Each single trial is finite, but both raised values together are not.
    let deck = ".TITLE Overflow\nI1 0 out 1.5e305\nR1 out 0 1k\n";
    let mut circuit = parse_netlist(deck).unwrap();
    let before = element_values(&circuit);
    let study = WorstCaseAnalysis::new().with_tolerance(0.15);
    assert!(study.run(&mut circuit, "out").is_err());
    assert_eq!(element_values(&circuit), before);
}
