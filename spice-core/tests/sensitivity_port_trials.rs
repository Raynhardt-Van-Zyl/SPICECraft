use spice_core::{
    analysis::{sens::SensValue, SensitivityAnalysis},
    circuit::{Circuit, Element, ElementState, ElementType},
    parser::parse_netlist,
    stamping::{ComplexEquationSystem, EquationSystem},
    SpicError,
};
use std::{any::Any, cell::RefCell, cmp::Ordering};

const NOMINAL: f64 = 2.;

// This custom source has a scalar parameter but no built-in derivative
// stamp. Treating it as a unit current injection would miss dI/dp = 2p.
struct TrialSource {
    a: usize,
    b: usize,
    value: f64,
    fail: Option<Ordering>,
    stamps: RefCell<Vec<Ordering>>,
}

impl Element for TrialSource {
    fn element_type(&self) -> ElementType {
        ElementType::CurrentSource
    }

    fn get_nodes(&self) -> Vec<usize> {
        vec![self.a, self.b]
    }

    fn get_name(&self) -> &str {
        "Icustom"
    }

    fn stamp_dc(&self, eq: &mut EquationSystem) {
        let trial = self.value.total_cmp(&NOMINAL);
        self.stamps.borrow_mut().push(trial);
        let current = if self.fail == Some(trial) {
            f64::NAN
        } else {
            1. + self.value * self.value
        };
        eq.add_rhs(self.a - 1, -current);
        eq.add_rhs(self.b - 1, current);
    }

    fn stamp_ac(&self, _: &mut ComplexEquationSystem, _: f64) {}

    fn stamp_transient(&self, _: &mut EquationSystem, _: f64, _: &ElementState) {}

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

fn fixture(nonlinear: bool, fail: Option<Ordering>) -> Circuit {
    // A diode across the ideal reference supply forces nonlinear bias
    // solves without changing either measured response. The sense branch
    // follows another voltage source and has zero voltage at every trial.
    let diode = if nonlinear {
        "D1 0 ref DM\n.MODEL DM D(IS=1p)"
    } else {
        ""
    };
    let mut circuit = parse_netlist(&format!(
        "Vref ref 0 1\nVsEnse sense 0 0\nRa a sense 2\nRb b ref 3\n{diode}"
    ))
    .unwrap();
    circuit.add_element(Box::new(TrialSource {
        a: circuit.get_node_index("a").unwrap(),
        b: circuit.get_node_index("b").unwrap(),
        value: NOMINAL,
        fail,
        stamps: RefCell::default(),
    }));
    circuit
}

fn check_trials(circuit: &Circuit) {
    let trial = circuit
        .elements()
        .last()
        .unwrap()
        .as_any()
        .downcast_ref::<TrialSource>()
        .unwrap();
    assert_eq!(trial.value, NOMINAL);
    // A nonlinear solve may stamp the same trial several times.
    let mut seen = trial.stamps.borrow().clone();
    seen.dedup();
    let mut expected = vec![Ordering::Equal, Ordering::Greater];
    if trial.fail != Some(Ordering::Greater) {
        expected.push(Ordering::Less);
    }
    assert_eq!(seen, expected);
}

fn close(actual: f64, expected: f64) {
    assert!(
        (actual / expected - 1.).abs() < 1e-8,
        "{actual} vs {expected}"
    );
}

fn check_derivative(entries: &[SensValue], output: f64, derivative: f64) {
    let entry = entries
        .iter()
        .find(|entry| entry.element_name == "Icustom")
        .unwrap();
    assert_eq!(entry.parameter, "VALUE");
    close(entry.sensitivity, derivative);
    close(entry.normalized_sensitivity, NOMINAL * derivative / output);
}

#[test]
fn differential_trials_include_both_moving_nodes_and_preserve_polarity() {
    // Va = -2I, Vb = 1+3I and I(p)=1+p², up to the 1 pS node shunts.
    for nonlinear in [false, true] {
        for (pos, neg, sign) in [("a", "b", 1.), ("b", "a", -1.)] {
            let mut circuit = fixture(nonlinear, None);
            let report = SensitivityAnalysis::new()
                .run_differential(&mut circuit, pos, neg)
                .unwrap();
            assert_eq!(report.output_node, format!("V({pos},{neg})"));
            close(report.output_voltage, sign * -26.);
            check_derivative(&report.sensitivities, sign * -26., sign * -20.);
            check_trials(&circuit);
        }
    }
}

#[test]
fn current_trials_read_the_named_branch_in_both_bias_solve_paths() {
    for nonlinear in [false, true] {
        let mut circuit = fixture(nonlinear, None);
        let report = SensitivityAnalysis::new()
            .run_current(&mut circuit, "vsENSE")
            .unwrap();
        assert_eq!(report.output_source, "VsEnse");
        // Current flows up through the sense supply, against its reference.
        close(report.output_current, -5.);
        check_derivative(&report.sensitivities, -5., -4.);
        check_trials(&circuit);
    }
}

#[test]
fn a_failed_upper_or_lower_trial_restores_the_custom_parameter_on_either_port() {
    for failure in [Ordering::Greater, Ordering::Less] {
        for nonlinear in [false, true] {
            for current in [false, true] {
                let mut circuit = fixture(nonlinear, Some(failure));
                let analysis = SensitivityAnalysis::new();
                let error = if current {
                    analysis.run_current(&mut circuit, "Vsense").unwrap_err()
                } else {
                    analysis
                        .run_differential(&mut circuit, "a", "b")
                        .unwrap_err()
                };
                assert!(matches!(error, SpicError::Solver(_)), "{error}");
                check_trials(&circuit);
            }
        }
    }
}
