use super::*;
use crate::{
    analysis::{DCAnalysis, TransferFunctionAnalysis},
    parser::parse_netlist,
};
use std::{cell::Cell, fmt::Write};

// Counts include the operating point. Compare against the same bias solved
// alone, without coupling the test to a particular Newton iteration count.
thread_local! {
    static FACTORS: Cell<usize> = const { Cell::new(0) };
    static DRIVES: Cell<usize> = const { Cell::new(0) };
}

pub(super) fn count_factorization() {
    FACTORS.set(FACTORS.get() + 1);
}

pub(super) fn count_drive() {
    DRIVES.set(DRIVES.get() + 1);
}

fn counts() -> (usize, usize) {
    (FACTORS.take(), DRIVES.take())
}

#[test]
fn transfer_factors_once_after_bias_and_skips_redundant_drives() {
    let tf = TransferFunctionAnalysis::new();
    for sparse in [false, true] {
        let mut deck = String::from(
            "Vin in 0 5\nRtop in out 1k\nRload out ret 2k\nVsense ret 0 0.2\nI1 0 out 1m\n",
        );
        if sparse {
            for i in 0..SolverConfig::default().sparse_threshold {
                writeln!(deck, "R{i} x{i} 0 1k").unwrap();
            }
        }
        let mut circuit = parse_netlist(&deck).unwrap();
        counts();
        DCAnalysis::new().operating_point_state(&circuit).unwrap();
        let (factors, drives) = counts();

        // The incremental current through Vsense is 1 V / (1k + 2k).
        // Neither the current source nor the sensor's offset drives either test.
        let result = tf.run_current(&circuit, "Vin", "Vsense").unwrap();
        assert_eq!(counts(), (factors + 1, drives + 2));
        assert!((result.gain * 3000. - 1.).abs() < 1e-8);
        assert!((result.input_impedance - 3000.).abs() < 1e-4);
        assert!((result.output_impedance - 3000.).abs() < 1e-4);

        let result = tf
            .run_differential(&mut circuit, "I1", "out", "ret")
            .unwrap();
        assert_eq!(counts(), (factors + 1, drives + 2));
        assert!((result.gain - 2000. / 3.).abs() < 1e-5);
        assert!((result.output_impedance - 2000. / 3.).abs() < 1e-5);

        let same = tf.run_current(&circuit, "Vin", "Vin").unwrap();
        assert_eq!(counts(), (factors + 1, drives + 1));
        assert_eq!(same.input_impedance, same.output_impedance);
        let short = tf
            .run_differential(&mut circuit, "Vin", "out", "out")
            .unwrap();
        assert_eq!(counts(), (factors + 1, drives + 1));
        assert_eq!((short.gain, short.output_impedance), (0., 0.));
    }
}

#[test]
fn nonfinite_input_impedance_aborts_before_the_output_drive() {
    // Cancel the 1 pS shunt so the input branch draws exactly zero current.
    let mut circuit = parse_netlist("Vin in 0 0\nG1 in 0 in 0 -1p\nR1 out 0 1k\n").unwrap();
    counts();
    DCAnalysis::new().operating_point_state(&circuit).unwrap();
    let (factors, drives) = counts();
    let error = TransferFunctionAnalysis::new()
        .run(&mut circuit, "Vin", "out")
        .unwrap_err();
    assert!(
        error.to_string().contains("Non-finite input impedance"),
        "{error}"
    );
    assert_eq!(counts(), (factors + 1, drives + 1));
}

#[test]
fn each_rhs_matches_a_fresh_solve_and_the_original_nonsymmetric_equations() {
    for config in [
        SolverConfig::new(0),
        SolverConfig::new(0).with_sparse_disabled(),
    ] {
        let mut matrix = MNAMatrix::with_config(2, config);
        matrix.eq.add_matrix(0, 0, 4.);
        matrix.eq.add_matrix(0, 1, -2.);
        matrix.eq.add_matrix(1, 0, -1.);
        matrix.eq.add_matrix(1, 1, 2.);
        let mut reference = matrix.clone();
        {
            let mut system = matrix.fixed_dc();
            for rhs in [[1., 0.], [0., -1.], [1., -1.]] {
                system.rhs_mut().copy_from_slice(&rhs);
                reference.eq.rhs.copy_from_slice(&rhs);
                let x = system.solve().unwrap();
                assert_eq!(x, reference.solve_dc().unwrap());
                assert!((4. * x[0] - 2. * x[1] - rhs[0]).abs() < 1e-12);
                assert!((-x[0] + 2. * x[1] - rhs[1]).abs() < 1e-12);
            }
            system.rhs_mut()[0] = f64::NAN;
            assert!(
                matches!(system.solve(), Err(SpicError::Solver(message)) if message.contains("right-hand side"))
            );
        }
        // Keep the same sparsity pattern but change a coefficient.
        matrix.eq.add_matrix(0, 0, 4.);
        matrix.eq.rhs.copy_from_slice(&[1., 0.]);
        let x = matrix.fixed_dc().solve().unwrap();
        assert!((x[0] - 1. / 7.).abs() < 1e-12);
        assert!((x[1] - 1. / 14.).abs() < 1e-12);
    }
}

#[test]
fn an_equilibrated_retry_does_not_replace_the_original_matrix_for_later_drives() {
    for config in [
        SolverConfig::new(0),
        SolverConfig::new(0).with_sparse_disabled(),
    ] {
        let mut matrix = MNAMatrix::with_config(2, config);
        for (row, col, sign) in [(0, 0, 1.), (0, 1, 1.), (1, 0, 1.), (1, 1, -1.)] {
            matrix.eq.add_matrix(row, col, sign * 1e308);
        }
        let original = matrix.eq.matrix_entries.clone();
        let mut system = matrix.fixed_dc();
        for [a, b] in [[0., 0.], [1., 0.], [0., 1.]] {
            system.rhs_mut().copy_from_slice(&[a * 1e308, b * 1e308]);
            let x = system.solve().unwrap();
            assert!((x[0] + x[1] - a).abs() < 1e-12);
            assert!((x[0] - x[1] - b).abs() < 1e-12);
            assert_eq!(system.matrix().eq.matrix_entries, original);
        }
    }
}
