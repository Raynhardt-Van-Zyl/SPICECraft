//! Check real verification against the original full-range two-pass calculation.
use super::*;
use proptest::prelude::*;

fn assert_same_rows(system: &EquationSystem, x: &DVector<f64>, ordinary: bool) {
    assert_eq!(ordinary_rows(system, x).is_some(), ordinary);
    let expected = residual_rows(system, x, system.sparse_entries()).unwrap();
    let actual = verification_rows(system, x).unwrap();
    assert_eq!(actual.len(), expected.len());
    for (new, old) in actual.iter().zip(&expected) {
        assert_eq!(new.exponent, old.exponent);
        assert_eq!(new.sum.to_bits(), old.sum.to_bits());
        assert_eq!(new.correction.to_bits(), old.correction.to_bits());
        assert_eq!(new.magnitude.to_bits(), old.magnitude.to_bits());
        assert_eq!(new.is_small(), old.is_small());
        assert_eq!(
            new.unscaled().map(f64::to_bits),
            old.unscaled().map(f64::to_bits)
        );
    }
}

fn operand() -> impl Strategy<Value = f64> {
    let bits = (any::<bool>(), 823_u64..=1223, 0_u64..1 << 52);
    prop_oneof![
        4 => bits.prop_map(|(neg, exp, fraction)| {
            f64::from_bits(((neg as u64) << 63) | (exp << 52) | fraction)
        }),
        1 => prop::sample::select(vec![0., -0., 1., -1.]),
    ]
}

proptest! {
    #[test]
    fn ordinary_rows_match_full_range_arithmetic(
        entries in prop::collection::vec(operand(), 24),
    ) {
        let mut values = entries.into_iter();
        let mut system = EquationSystem::new(4);
        let x = DVector::from_iterator(4, values.by_ref().take(4));
        system.rhs = DVector::from_iterator(4, values.by_ref().take(4));
        for (i, a) in values.enumerate() {
            system.matrix_entries.insert((i / 4, i % 4), a);
        }
        assert_same_rows(&system, &x, true);
    }
}

proptest! {
    #[test]
    fn mixed_scales_match_the_original_row_bits(
        solution_exp in -400_i32..=400,
        product_exp in -400_i32..=400,
        rhs_exp in -400_i32..=400,
        terms in prop::collection::vec((any::<bool>(), 0_u64..1 << 52), 9),
    ) {
        let number = |i: usize, exp: i32| {
            let (negative, fraction) = terms[i];
            f64::from_bits(((negative as u64) << 63) | (((exp + 1023) as u64) << 52) | fraction)
        };
        let mut system = EquationSystem::new(4);
        system.rhs[0] = number(0, rhs_exp);
        let mut x = DVector::zeros(4);
        for (j, (xe, pe)) in [(solution_exp, product_exp), (-solution_exp, -product_exp),
                              (400, -400), (-400, 400)].into_iter().enumerate() {
            x[j] = number(j + 1, xe);
            system.matrix_entries.insert((0, j), number(j + 5, pe - xe));
        }
        assert_same_rows(&system, &x, true);
    }
}

#[test]
fn the_product_range_controls_the_fast_path() {
    let pow = |e| 2.0_f64.powi(e);
    for (a, x, b, fast) in [
        (pow(-800), pow(400), pow(400), true),
        (pow(800), pow(-400), pow(-400), true),
        (pow(-800).next_down(), pow(400), 0., true),
        (pow(801), pow(-400), 0., false),
        (pow(401), 0., pow(401), false),
        (pow(-401), 1., 0., true),
        (pow(-900), 1., pow(70), true),
        (pow(-900), 1., pow(71), false),
        (pow(-901), 1., 0., false),
        (pow(-570), 1., pow(400), true),
        (pow(-571), 1., pow(400), false),
        (pow(-1022), pow(122), 0., true),
        (pow(-1022).next_down(), pow(123), 0., false),
        (pow(401), 1., 0., false),
        (f64::MAX, -0., 0., true),
        (f64::from_bits(1), 0., 0., true),
        (f64::from_bits(1), pow(400), 0., false),
        (1.5e-68, 3.3, 1e-14, true),
    ] {
        let mut system = EquationSystem::new(1);
        system.rhs[0] = b;
        system.matrix_entries.insert((0, 0), a);
        assert_same_rows(&system, &DVector::from_element(1, x), fast);
    }
}

#[test]
fn cancellation_at_the_scale_limits_and_extreme_fallbacks() {
    let tiny = f64::from_bits(1);
    let lo = 2.0_f64.powi(-200);
    let hi = 2.0_f64.powi(201).next_down();
    for (a, b, x, ordinary) in [
        (hi, lo, hi, true),
        (lo, hi, lo, true),
        (1., -0., -0., true),
        (lo.next_down(), 1., 1., true),
        (hi.next_up(), 1., 1., true),
        (1., tiny, 1., false),
        (tiny, 1., 1., false),
        (1., 1., tiny, false),
        (tiny, tiny, tiny, false),
        (f64::MAX, -tiny, f64::MAX, false),
    ] {
        let mut system = EquationSystem::new(4);
        system.rhs[0] = b;
        for (column, coefficient) in [a, -a, lo, -0.].into_iter().enumerate() {
            system.matrix_entries.insert((0, column), coefficient);
        }
        assert_same_rows(&system, &DVector::from_vec(vec![x, x, lo, 1.]), ordinary);
    }
}

#[test]
fn an_extreme_diode_term_can_cancel_at_the_normal_boundary() {
    let mut system = EquationSystem::new(4);
    let lo = 2.0_f64.powi(-900);
    let hi = 2.0_f64.powi(70);
    for (column, g) in [hi, -hi, lo.next_up(), -lo].into_iter().enumerate() {
        system.matrix_entries.insert((0, column), g);
    }
    let x = DVector::from_element(4, 1.);
    assert_same_rows(&system, &x, true);
    let row = &ordinary_rows(&system, &x).unwrap()[0];
    assert_eq!((row.sum + row.correction).abs(), f64::MIN_POSITIVE);
}

#[test]
fn cancellation_retains_one_quantum_at_the_largest_row_shift() {
    let lo = 2.0_f64.powi(-200);
    let hi = 2.0_f64.powi(200);
    let mut system = EquationSystem::new(4);
    for (column, a) in [hi, -hi, lo.next_up(), -lo].into_iter().enumerate() {
        system.add_matrix(0, column, a);
    }
    let x = DVector::from_vec(vec![hi, hi, lo, lo]);
    assert_same_rows(&system, &x, true);
    let row = verification_rows(&system, &x).unwrap()[0];
    assert_eq!(row.exponent, 400);
    assert_eq!(row.sum + row.correction, -2.0_f64.powi(-852));
    assert_eq!(row.unscaled(), Some(-2.0_f64.powi(-452)));
}

#[test]
fn adjacent_values_straddle_the_same_acceptance_boundary() {
    let boundary = (1. + RELATIVE_TOLERANCE) / (1. - RELATIVE_TOLERANCE);
    for scale in [2.0_f64.powi(-200), 1., 2.0_f64.powi(200)] {
        let mut system = EquationSystem::new(1);
        system.rhs[0] = scale;
        system.add_matrix(0, 0, scale);
        for (value, accepted) in [(boundary, true), (boundary.next_up(), false)] {
            let x = DVector::from_element(1, value);
            assert_same_rows(&system, &x, true);
            assert_eq!(verify(&system, &x).is_ok(), accepted);
        }
    }
}

#[test]
fn malformed_inputs_retain_validation_order_even_for_zero_products() {
    let mut system = EquationSystem::new(1);
    system.matrix_entries.insert((0, 0), f64::NAN);
    for (rhs, value) in [(f64::INFINITY, f64::NAN), (f64::INFINITY, 0.), (0., -0.)] {
        system.rhs[0] = rhs;
        let x = DVector::from_element(1, value);
        let expected = residual_rows(&system, &x, system.sparse_entries())
            .err()
            .unwrap();
        assert_eq!(
            verify(&system, &x).unwrap_err().to_string(),
            expected.to_string()
        );
    }
}

// cargo test --release --locked -p spice-core --lib profile_real_residual -- --ignored --nocapture
#[test]
#[ignore = "release microbenchmark for repeated verification of the same sparse system"]
fn profile_real_residual() {
    for (label, n, history, extreme) in [
        ("DC", 8, 0., false),
        ("DC", 128, 0., false),
        ("DC", 2048, 0., false),
        ("TRAN", 128, 0.017, false),
        ("TRAN", 2048, 0.017, false),
        ("fallback", 128, 0., true),
    ] {
        // Unit-voltage ladder with a sparse DC drive or a companion
        // conductance and history current at every node.
        let mut system = EquationSystem::new(n);
        let x = DVector::from_element(n, 1.);
        let g = 0.001;
        for i in 0..n {
            system.add_matrix(i, i, 2. * g + history);
            system.rhs[i] = history;
            if i > 0 {
                system.add_matrix(i - 1, i, -g);
                system.add_matrix(i, i - 1, -g);
            }
        }
        system.rhs[0] += g;
        system.rhs[n - 1] += g;
        if extreme {
            system.rhs[n / 2] = f64::from_bits(1);
        }
        assert_same_rows(&system, &x, !extreme);

        let [old, new] = median_ns_per_row(&system, &x);
        eprintln!(
            "{label:8} {n:4} rows: median {old:.2} -> {new:.2} ns/row ({:.2}x)",
            old / new
        );
    }
    profile_reverse_diode();
}

fn median_ns_per_row(system: &EquationSystem, x: &DVector<f64>) -> [f64; 2] {
    use std::{hint::black_box, time::Instant};
    let n = system.num_nodes;
    let repetitions = 131072 / n;
    let measure = |optimized| {
        let start = Instant::now();
        for _ in 0..repetitions {
            let (a, x) = (black_box(system), black_box(x));
            let rows = if optimized {
                verification_rows(a, x)
            } else {
                residual_rows(a, x, a.sparse_entries())
            }
            .unwrap();
            assert!(black_box(&rows).iter().all(RowResidual::is_small));
        }
        start.elapsed().as_secs_f64() * 1e9 / (repetitions * n) as f64
    };
    let mut samples = [[0.; 2]; 7];
    for (round, pair) in samples.iter_mut().enumerate() {
        for i in [round % 2, 1 - round % 2] {
            pair[i] = measure(i == 1);
        }
    }
    [0, 1].map(|i| {
        let mut times = samples.map(|pair| pair[i]);
        times.sort_by(f64::total_cmp);
        times[3]
    })
}

fn diode_ladder(rail: f64) -> (EquationSystem, DVector<f64>) {
    use crate::{analysis::DCAnalysis, parser::parse_netlist, solver::MNAMatrix};
    use std::fmt::Write;

    // Two non-ground diode terminals preserve both off-diagonal
    // conductances. Only the diagonal entries also receive shunts.
    let mut deck =
        format!("Vrail n0 0 {rail}\nRload low 0 1k\nD1 low n0 DM\n.model DM D(IS=1e-14)\n");
    for i in 1..=2045 {
        writeln!(deck, "R{i} n{} n{i} 1k", i - 1).unwrap();
    }
    deck.push_str("Rend n2045 0 1k");
    let circuit = parse_netlist(&deck).unwrap();
    let (_, bias) = DCAnalysis::new().operating_point_state(&circuit).unwrap();
    let mut matrix = MNAMatrix::stamp_operating_point(&circuit, &bias);
    let solution = matrix.solve_dc().unwrap();
    assert_eq!(matrix.eq.num_nodes, 2048);
    (matrix.eq, solution)
}

fn profile_reverse_diode() {
    use std::collections::{hash_map::RandomState, HashMap};

    let mut cases = [
        diode_ladder(1.),
        diode_ladder(3.3),
        diode_ladder(10.),
        diode_ladder(16.),
    ];
    let keys = cases[0]
        .0
        .matrix_entries
        .keys()
        .copied()
        .collect::<Vec<_>>();
    assert_eq!(keys.len(), cases[1].0.matrix_entries.len());
    // Only the two small off-diagonal conductances at 16 V should
    // trigger the fallback. The 3.3 V case used to be excluded too.
    let mut probe = cases[3].0.clone();
    probe
        .matrix_entries
        .retain(|_, g| g.abs() >= 2.0_f64.powi(-200));
    assert!(ordinary_rows(&probe, &cases[3].1).is_some());
    let mut samples = [[0.; 13]; 31];
    for (round, sample) in samples.iter_mut().enumerate() {
        // Fresh order per pair, identical entry order for both voltages.
        let state = RandomState::new();
        for (system, _) in &mut cases {
            let mut entries = HashMap::with_capacity_and_hasher(keys.len(), state.clone());
            entries.extend(keys.iter().map(|k| (*k, system.matrix_entries[k])));
            system.matrix_entries = entries;
        }
        for (system, _) in &cases[1..] {
            assert!(cases[0]
                .0
                .matrix_entries
                .keys()
                .eq(system.matrix_entries.keys()));
        }
        let mut tiny = cases[3]
            .0
            .sparse_entries()
            .enumerate()
            .filter(|(_, (_, _, value))| value.abs() < 2.0_f64.powi(-200));
        let (index, (_, _, g)) = tiny.next().unwrap();
        assert!((1e-283..1e-279).contains(&g.abs()));
        assert_eq!(tiny.count(), 1);
        sample[12] = 100. * index as f64 / keys.len() as f64;
        for offset in 0..cases.len() {
            let i = (round + offset) % cases.len();
            let (a, x) = &cases[i];
            assert_same_rows(a, x, i != 3);
            let [old, new] = median_ns_per_row(a, x);
            sample[3 * i..3 * i + 3].copy_from_slice(&[old, new, old / new]);
        }
    }
    for (index, label) in [
        "1 V two passes (ns/row)",
        "1 V guarded (ns/row)",
        "1 V ratio",
        "3.3 V two passes (ns/row)",
        "3.3 V guarded (ns/row)",
        "3.3 V ratio",
        "10 V two passes (ns/row)",
        "10 V guarded (ns/row)",
        "10 V ratio",
        "16 V two passes (ns/row)",
        "16 V guarded (ns/row)",
        "16 V ratio",
        "16 V before first outlier (%)",
    ]
    .iter()
    .enumerate()
    {
        let mut sorted = samples.map(|sample| sample[index]);
        sorted.sort_by(f64::total_cmp);
        eprintln!(
            "{label:31} p10 {:.3}, p50 {:.3}, p90 {:.3}",
            sorted[3], sorted[15], sorted[27]
        );
    }
}
