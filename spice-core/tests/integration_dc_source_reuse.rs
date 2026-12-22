use spice_core::{
    analysis::{DCAnalysis, DCSweepAnalysis},
    circuit::{elements::Resistor, Element, ElementState, ElementType},
    parser::parse_netlist,
    stamping::{ComplexEquationSystem, EquationSystem},
    SpicError,
};
use std::any::Any;

#[test]
fn current_injections_keep_source_order_rounding_and_both_pin_signs() {
    let deck = "Ibefore 0 a 1e16
Ioffset 0 b 2
Idrive a b 1e100
Iafter a 0 1e16
Ra a 0 1
Rb b 0 1";
    let mut circuit = parse_netlist(deck).unwrap();
    let sweep = DCSweepAnalysis::new()
        .sweep_1d(&mut circuit, "Idrive", 1., 5., 5)
        .unwrap();
    assert_eq!(circuit.elements()[2].get_value(), 1e100);
    let mut cold = parse_netlist(deck).unwrap();
    for (&i, row) in sweep.source_values.iter().zip(&sweep.node_voltages) {
        cold.elements_mut()[2].set_value(i);
        assert_eq!(*row, DCAnalysis::new().run(&cold).unwrap());
        // Values around 1e16 are spaced two units apart. Summing the two
        // constant offsets first would produce -i instead of these steps.
        let a = ((1e16 - i) - 1e16) / (1. + 1e-12);
        assert!((row[0] - a).abs() < 1e-12);
        assert!((row[1] - (2. + i) / (1. + 1e-12)).abs() < 1e-12);
    }
}

#[test]
fn trial_values_replace_even_an_overflowing_nominal_rhs_and_restore_on_failure() {
    let deck = "I1 0 x 1e308\nI2 0 x 1e308\nR1 x 0 1";
    let mut circuit = parse_netlist(deck).unwrap();
    let sweep = DCSweepAnalysis::new();
    let valid = sweep.sweep_1d(&mut circuit, "I1", -1e308, 0., 3).unwrap();
    assert_eq!(valid.node_voltages[0][0], 0.);
    assert!((valid.node_voltages[2][0] / 1e308 - 1.).abs() < 1e-10);
    let expected = DCAnalysis::new().run(&circuit).unwrap_err();
    let failure = sweep
        .sweep_1d(&mut circuit, "I1", 0., 1e308, 3)
        .unwrap_err();
    assert_eq!(failure.to_string(), expected.to_string());
    assert!(matches!(failure, SpicError::Solver(message) if message.contains("non-finite")));
    assert_eq!(circuit.elements()[0].get_value(), 1e308);
}

#[test]
fn invalid_tolerances_and_small_iteration_budgets_still_use_bias_validation() {
    let mut circuit = parse_netlist("V1 n 0 4\nR1 n 0 1k").unwrap();
    for (iterations, vntol) in [(0, 1e-6), (1, 1e-6), (200, 0.), (200, f64::NAN)] {
        let mut sweep = DCSweepAnalysis::new();
        sweep.newton.max_iterations = iterations;
        sweep.newton.vntol = vntol;
        let expected = DCAnalysis {
            newton: sweep.newton,
        }
        .run(&circuit)
        .unwrap_err();
        let error = sweep.sweep_1d(&mut circuit, "V1", 0., 1., 2).unwrap_err();
        assert_eq!(error.to_string(), expected.to_string());
        assert_eq!(circuit.elements()[0].get_value(), 4.);
    }
}

// A wrapper can advertise the resistor's type and expose its parameters
// through as_any(), yet still stamp a different conductance at each trial.
struct Load(Resistor);

impl Element for Load {
    fn element_type(&self) -> ElementType {
        ElementType::Resistor
    }

    fn get_nodes(&self) -> Vec<usize> {
        self.0.get_nodes()
    }

    fn get_name(&self) -> &str {
        self.0.get_name()
    }

    fn stamp_dc(&self, eq: &mut EquationSystem) {
        let v = eq.rhs[eq.branch_current_index("Vin").unwrap()];
        let row = self.0.node_p - 1;
        eq.add_matrix(row, row, 1. + v.abs());
    }

    fn stamp_ac(&self, _: &mut ComplexEquationSystem, _: f64) {}

    fn stamp_transient(&self, _: &mut EquationSystem, _: f64, _: &ElementState) {}

    fn as_any(&self) -> &dyn Any {
        &self.0
    }
}

#[test]
fn custom_stamps_cannot_opt_in_by_exposing_a_builtin_resistor() {
    let mut circuit = parse_netlist("Vin in 0 5\nR1 in out 1").unwrap();
    let out = circuit.get_node_index("out").unwrap();
    circuit.add_element(Box::new(Load(Resistor::new("Rload", out, 0, 1.))));
    let result = DCSweepAnalysis::new()
        .sweep_step(&mut circuit, "Vin", -1., 2., 1.)
        .unwrap();
    for (&v, row) in result.source_values.iter().zip(&result.node_voltages) {
        assert!((row[out - 1] - v / (2. + v.abs() + 1e-12)).abs() < 1e-12);
    }
    assert_eq!(circuit.elements()[0].get_value(), 5.);
}

#[cfg(feature = "experimental-dc-batch")]
#[test]
fn sparse_blocks_and_tail_match_each_ordered_drive_and_restore_the_nominal_bias() {
    use std::fmt::Write;
    let mut deck = String::from("Vdrive n0 0 2\nIdrive n17 n75 -2m\nIoffset 0 n75 250u\n");
    for i in 0..128 {
        writeln!(deck, "R{i} n{i} n{} 1k", i + 1).unwrap();
    }
    deck.push_str("Rload n128 0 2k");
    let mut circuit = parse_netlist(&deck).unwrap();
    let mut cold = parse_netlist(&deck).unwrap();
    for (index, (name, peak)) in [("Vdrive", 1.), ("Idrive", 1e-3)].into_iter().enumerate() {
        let old = circuit.elements()[index].get_value();
        for count in [2, 8, 9, 19] {
            let sweep = DCSweepAnalysis::new()
                .sweep_1d(&mut circuit, name, peak, -peak, count)
                .unwrap();
            assert_eq!(sweep.node_voltages.len(), count);
            for (&value, row) in sweep.source_values.iter().zip(sweep.node_voltages) {
                cold.elements_mut()[index].set_value(value);
                assert_eq!(row, DCAnalysis::new().run(&cold).unwrap());
            }
            assert_eq!(circuit.elements()[index].get_value(), old);
        }
        cold.elements_mut()[index].set_value(old);
    }
}

#[cfg(feature = "experimental-dc-batch")]
#[test]
fn sparse_late_rhs_overflow_restores_the_swept_source() {
    use std::fmt::Write;
    let mut deck = String::from("I1 0 x 1\nI2 0 x 1e308\nR1 x 0 1\n");
    for i in 0..110 {
        writeln!(deck, "Rpad{i} n{i} 0 1k").unwrap();
    }
    let mut circuit = parse_netlist(&deck).unwrap();
    let sweep = DCSweepAnalysis::new();
    sweep.sweep_1d(&mut circuit, "I1", 0., 7e307, 8).unwrap();
    let error = sweep
        .sweep_1d(&mut circuit, "I1", 0., 1e308, 11)
        .unwrap_err();
    assert!(matches!(error, SpicError::Solver(message) if message.contains("non-finite")));
    assert_eq!(circuit.elements()[0].get_value(), 1.);
}
