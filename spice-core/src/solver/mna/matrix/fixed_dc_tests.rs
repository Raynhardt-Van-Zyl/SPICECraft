use super::*;
use crate::{
    analysis::{DCAnalysis, DCSweepAnalysis, TransferFunctionAnalysis},
    netlist::DcSweepRange,
    parser::parse_netlist,
};
use std::{cell::Cell, fmt::Write};

// Counts include the operating point. Compare against the same bias solved
// alone, without coupling the test to a particular Newton iteration count.
thread_local! {
    static FACTORS: Cell<usize> = const { Cell::new(0) };
    static BATCHES: Cell<usize> = const { Cell::new(0) };
    static DRIVES: Cell<usize> = const { Cell::new(0) };
}

pub(super) fn count_batch() {
    BATCHES.set(BATCHES.get() + 1);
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
fn fixed_source_sweeps_factor_once_and_record_the_same_currents_as_cold_solves() {
    for sparse in [false, true] {
        let mut deck = String::from(
            "Vdrive in ref 2\nVref ref 0 -0.5\nRtop in a 1k TC1=1m\nRload b ref 2k\n\
             Rlink a b 4k\nIoffset 0 b 250u\nIdrive a b 3m\n.TEMP 57\n",
        );
        if sparse {
            for i in 0..SolverConfig::default().sparse_threshold {
                writeln!(deck, "R{i} x{i} 0 1k").unwrap();
            }
        }
        let mut circuit = parse_netlist(&deck).unwrap();
        for (target, step) in [("vDrive", 0.5), ("IDRIVE", 0.001)] {
            let index = circuit
                .elements()
                .iter()
                .position(|e| e.get_name().eq_ignore_ascii_case(target))
                .unwrap();
            let nominal = circuit.elements()[index].get_value();
            let mut branches = Vec::new();
            counts();
            let sweep = DCSweepAnalysis::new()
                .sweep_step_recording(
                    &mut circuit,
                    target,
                    2. * step,
                    -2.5 * step,
                    -step,
                    |state| {
                        branches.push(state.branch_currents.clone());
                        Ok(())
                    },
                )
                .unwrap();
            assert_eq!(counts(), (1, 5));
            assert_eq!(circuit.elements()[index].get_value(), nominal);
            assert_eq!(sweep.source_name, target);
            assert_eq!(
                sweep.source_values,
                [2. * step, step, 0., -step, -2. * step]
            );
            assert_eq!(branches.len(), 5);
            let plain = DCSweepAnalysis::new()
                .sweep_1d(&mut circuit, target, 2. * step, -2. * step, 5)
                .unwrap();
            assert_eq!(counts(), (1, 5));
            assert_eq!(plain.node_voltages, sweep.node_voltages);
            let mut reference = parse_netlist(&deck).unwrap();
            for (row, &value) in sweep.source_values.iter().enumerate() {
                reference.elements_mut()[index].set_value(value);
                let (nodes, state) = DCAnalysis::new().operating_point_state(&reference).unwrap();
                assert_eq!(sweep.node_voltages[row], nodes);
                assert_eq!(branches[row], state.branch_currents);
            }
        }
    }
}

#[test]
fn other_stamps_targets_and_nested_sweeps_retain_independent_factorizations() {
    const BASE: &str = "V1 in 0 1\nI1 0 out 1m\nR1 in out 1k TC1=1m\nR2 out 0 1k\n";
    let sweep = DCSweepAnalysis::new();
    for (target, extra, start, stop) in [
        ("R1", "", 1000., 2000.),
        ("TEMP", "", 27., 57.),
        ("V1", "C1 out 0 10u", 0., 1.),
        ("V1", "Ecopy copy 0 out 0 2", 0., 1.),
        ("V1", "D1 out 0 DM\n.model DM D(IS=1p)", 0., 1.),
    ] {
        let mut circuit = parse_netlist(&format!("{BASE}{extra}")).unwrap();
        counts();
        let result = sweep
            .sweep_1d(&mut circuit, target, start, stop, 3)
            .unwrap();
        let (factors, drives) = counts();
        assert_eq!(result.node_voltages.len(), 3);
        assert!(drives >= 3 && factors == drives, "{target} {extra}");
    }
    let mut circuit = parse_netlist(BASE).unwrap();
    let axis = |target: &str, step| DcSweepRange {
        target: target.into(),
        start: 0.,
        stop: step,
        step,
    };
    counts();
    let rows = sweep
        .sweep_2d(&mut circuit, &axis("V1", 2.), &axis("I1", 1e-3))
        .unwrap();
    assert_eq!(rows.node_voltages.len(), 4);
    let (factors, drives) = counts();
    assert!(drives >= 4 && factors == drives);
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

// A shunt resistor at every node, resistors to the next width nodes,
// and a voltage source on node zero. Its branch forces a zero diagonal.
fn pivoting_network(nodes: usize, width: usize) -> MNAMatrix {
    let mut mna = MNAMatrix::new(nodes + 1);
    for i in 0..nodes {
        mna.eq.add_matrix(i, i, 0.0003 * (1 + i % 5) as f64);
        for j in i + 1..nodes.min(i + width + 1) {
            let g = ((i * 11 + j * 17) % 53 + 1) as f64 * 7e-6;
            mna.eq.add_matrix(i, i, g);
            mna.eq.add_matrix(j, j, g);
            mna.eq.add_matrix(i, j, -g);
            mna.eq.add_matrix(j, i, -g);
        }
    }
    mna.eq.add_matrix(0, nodes, 1.);
    mna.eq.add_matrix(nodes, 0, 1.);
    mna
}

#[test]
fn fixed_dc_batch_matches_ordered_solves_on_pivoting_networks() {
    for (nodes, width) in [(98, 1), (99, 1), (127, 4), (160, 160)] {
        let mut matrix = pivoting_network(nodes, width);
        let mut baseline = matrix.clone();
        let mut system = matrix.fixed_dc();
        let mut reference = baseline.fixed_dc();
        for (index, k) in [8, 1, 2, 3, 4, 5, 6, 7, 8].into_iter().enumerate() {
            let drives: Vec<_> = (0..k)
                .map(|j| {
                    DVector::from_fn(nodes + 1, |i, _| {
                        if i == nodes {
                            j as f64 * 0.09 - 0.23
                        } else {
                            ((i * 13) % 37) as f64 * 7e-7
                        }
                    })
                })
                .collect();
            counts();
            BATCHES.take();
            let solved = system.solve_batch(drives.clone()).unwrap();
            assert_eq!(counts(), (usize::from(index == 0), k));
            assert_eq!(BATCHES.take(), usize::from(nodes >= 99 && k > 1));
            assert_eq!(solved.len(), drives.len());
            assert_eq!(&system.matrix().eq.rhs, drives.last().unwrap());
            for (rhs, actual) in drives.into_iter().zip(solved) {
                reference.rhs_mut().copy_from_slice(rhs.as_slice());
                let expected = reference.solve().unwrap();
                for (&a, &b) in actual.iter().zip(&expected) {
                    if width == nodes {
                        // faer 0.24 can use different dense kernels inside
                        // supernodes. This mesh differed by up to 7e-17
                        // in the initial x86-64 comparison.
                        assert!((a - b).abs() < 1e-14, "{a} vs {b}");
                    } else {
                        assert_eq!(a.to_bits(), b.to_bits(), "{nodes}, {k} drives: {a} vs {b}");
                    }
                }
            }
        }
    }
}

#[test]
fn fixed_dc_batch_preserves_rhs_failures_and_first_error_order() {
    let mut matrix = MNAMatrix::with_config(1, SolverConfig::new(0));
    matrix.eq.add_matrix(0, 0, 1e300);
    let mut system = matrix.fixed_dc();
    let rhs = |value| DVector::from_element(1, value);
    // x=1e-320 keeps only three digits. Even with an existing LU the
    // residual check on this particular column must still reject it.
    for last in [rhs(1.), rhs(f64::NAN), DVector::zeros(2)] {
        let error = system
            .solve_batch(vec![rhs(1.), rhs(1e-20), last])
            .unwrap_err();
        assert!(error.to_string().contains("residual"), "{error}");
        assert_eq!(system.matrix().eq.rhs, rhs(1e-20));
    }
    for invalid in [rhs(f64::NAN), DVector::zeros(2)] {
        let error = system
            .solve_batch(vec![rhs(2.), invalid, rhs(1e-20)])
            .unwrap_err();
        assert!(error.to_string().contains("right-hand"), "{error}");
    }
    let recovered = system.solve_batch(vec![rhs(1e300), rhs(-1e300)]).unwrap();
    assert!((recovered[0][0] - 1.).abs() < 1e-15);
    assert!((recovered[1][0] + 1.).abs() < 1e-15);
}

#[test]
fn fixed_dc_batch_replays_scaled_retry_and_following_drives() {
    let mut matrix = MNAMatrix::with_config(2, SolverConfig::new(0));
    for (row, col, sign) in [(0, 0, 1.), (0, 1, 1.), (1, 0, 1.), (1, 1, -1.)] {
        matrix.eq.add_matrix(row, col, sign * 1e308);
    }
    let mut baseline = matrix.clone();
    let mut reference = baseline.fixed_dc();
    // The first zero drive is solvable on the original factors, even
    // though a nonzero RHS requires equilibration to avoid overflow.
    let drives: Vec<_> = [[0., 0.], [1e308, 0.], [0., 1e308], [0., 0.]]
        .map(|rhs| DVector::from_column_slice(&rhs))
        .into();
    counts();
    let expected: Vec<_> = drives
        .iter()
        .map(|rhs| {
            reference.rhs_mut().copy_from_slice(rhs.as_slice());
            reference.solve().unwrap()
        })
        .collect();
    let scalar_counts = counts();
    assert!(scalar_counts.0 > 1);
    let actual = matrix.fixed_dc().solve_batch(drives).unwrap();
    assert_eq!(counts(), scalar_counts);
    assert_eq!(actual, expected);
}
