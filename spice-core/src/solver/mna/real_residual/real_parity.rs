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
        (pow(-800).next_down(), pow(400), 0., false),
        (pow(801), pow(-400), 0., false),
        (pow(401), 0., pow(401), false),
        (pow(-401), 1., 0., false),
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
    use std::{hint::black_box, time::Instant};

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

        let repetitions = 131072 / n;
        let measure = |optimized| {
            let start = Instant::now();
            for _ in 0..repetitions {
                let (a, x) = (black_box(&system), black_box(&x));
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
        let [old, new] = [0, 1].map(|i| {
            let mut times = samples.map(|pair| pair[i]);
            times.sort_by(f64::total_cmp);
            times[3]
        });
        eprintln!(
            "{label:8} {n:4} rows: median {old:.2} -> {new:.2} ns/row ({:.2}x)",
            old / new
        );
    }
}
