//! Check the optimized AC verifier against the original two-pass expansion.
use super::*;
use proptest::prelude::*;

fn expanded(equations: &impl AcSystem, solution: &DVector<Complex64>) -> Vec<[RowResidual; 2]> {
    let terms = || {
        let rhs = equations
            .rhs()
            .iter()
            .enumerate()
            .flat_map(|(row, b)| [(row, 0, b.re, 1.0), (row, 1, b.im, 1.0)]);
        let products = equations.sparse_entries().flat_map(|(row, column, a)| {
            let x = solution[column];
            [
                (row, 0, -a.re, x.re),
                (row, 0, a.im, x.im),
                (row, 1, -a.re, x.im),
                (row, 1, -a.im, x.re),
            ]
        });
        rhs.chain(products).filter_map(|(row, component, a, x)| {
            if a == 0.0 || x == 0.0 {
                return None;
            }
            let (ma, ea) = binary_parts(a);
            let (mx, ex) = binary_parts(x);
            Some((row, component, ma * mx, ea + ex))
        })
    };

    let mut rows = vec![[RowResidual::default(); 2]; equations.rhs().len()];
    for (row, _, _, exponent) in terms() {
        for component in &mut rows[row] {
            component.exponent = component.exponent.max(exponent);
        }
    }
    for (row, component, mantissa, exponent) in terms() {
        rows[row][component].add(mantissa, exponent);
    }
    rows
}

fn assert_same_rows(equations: &impl AcSystem, solution: &DVector<Complex64>) {
    let expected = expanded(equations, solution);
    let actual = ac_residual_rows(equations, solution, equations.sparse_entries()).unwrap();
    assert_eq!(actual.len(), expected.len());
    // Compare the full state used for both the acceptance test and the
    // correction RHS, including signed zeros and unrepresentable shifts.
    for (new, old) in actual.iter().flatten().zip(expected.iter().flatten()) {
        assert_eq!(new.exponent, old.exponent);
        assert_eq!(new.sum.to_bits(), old.sum.to_bits());
        assert_eq!(new.correction.to_bits(), old.correction.to_bits());
        assert_eq!(new.magnitude.to_bits(), old.magnitude.to_bits());
        assert_eq!(
            new.unscaled().map(f64::to_bits),
            old.unscaled().map(f64::to_bits)
        );
    }
}

fn component() -> impl Strategy<Value = f64> {
    // Uniform exponent fields expose extreme scales that are unlikely with
    // a bounded real-valued generator. Include exact zeros and subnormals.
    let bits = (any::<bool>(), 0_u64..2047, 0_u64..1 << 52);
    prop_oneof![
        5 => bits.prop_map(|(neg, exp, fraction)| {
            f64::from_bits(((neg as u64) << 63) | (exp << 52) | fraction)
        }),
        2 => prop::sample::select(vec![0., -0., 1., -1.]),
        1 => (1_u64..1 << 52).prop_map(f64::from_bits),
        1 => prop::sample::select(vec![
            f64::MAX, -f64::MAX, -f64::MIN_POSITIVE, -f64::from_bits(1),
        ]),
    ]
}

proptest! {
    #[test]
    fn ac_row_state_matches_expanded_products(
        entries in prop::collection::vec((component(), component()), 24),
    ) {
        let mut values = entries.into_iter().map(|(re, im)| Complex64::new(re, im));
        let mut system = ComplexEquationSystem::new(4);
        let solution = DVector::from_iterator(4, values.by_ref().take(4));
        system.rhs = DVector::from_iterator(4, values.by_ref().take(4));
        for (i, a) in values.enumerate() {
            // Keep explicit zeros, which occur in the compiled layout at DC.
            system.matrix_entries.insert((i / 4, i % 4), a);
        }
        assert_same_rows(&system, &solution);
    }
}

#[test]
fn empty_rows_and_extreme_cancellation_match_the_expansion() {
    let tiny = f64::from_bits(1);
    let mut system = ComplexEquationSystem::new(4);
    for (row, a) in [(0, f64::MAX), (1, tiny), (2, 0.), (3, -0.)] {
        system
            .matrix_entries
            .insert((row, 0), Complex64::new(a, -a));
        system
            .matrix_entries
            .insert((row, 1), Complex64::new(-a, a));
    }
    system.rhs[0] = Complex64::new(tiny, 0.);
    system.rhs[2] = Complex64::new(-tiny, f64::MAX);
    for x in [
        Complex64::new(f64::MAX, tiny),
        Complex64::new(-tiny, tiny),
        Complex64::new(0., -0.),
    ] {
        assert_same_rows(&system, &DVector::from_element(4, x));
    }
}
