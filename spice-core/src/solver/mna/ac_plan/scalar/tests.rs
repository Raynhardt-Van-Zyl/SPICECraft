use super::*;
use crate::{
    solver::{
        mna::ac_plan::AcPlan,
        sparse_solver::{blocks, take_factorization_counts, CachedSymbolic},
        SparseSolver,
    },
    stamping::ComplexEquationSystem,
};

#[test]
fn every_four_by_four_pattern_matches_full_singleton_decomposition() {
    for mask in 0u32..1 << 16 {
        let mut starts = vec![0];
        let mut rows = Vec::new();
        for column in 0..4 {
            rows.extend((0..4).filter(|row| mask & (1 << (4 * column + row)) != 0));
            starts.push(rows.len());
        }
        let pattern = SymbolicSparseColMatRef::new_checked(4, 4, &starts, None, &rows);
        let reference = blocks::analyze(pattern)
            .filter(|plan| plan.levels.iter().flatten().all(|block| block.len() == 1));
        let actual = ScalarPlan::compile(pattern);
        assert_eq!(actual.is_some(), reference.is_some(), "mask {mask:04x}");
        if let (Some(plan), Some(reference)) = (actual, reference) {
            let columns = reference.levels.iter().flatten().flatten().copied();
            assert!(plan.pivots.iter().map(|p| p.column).eq(columns));
            for p in plan.pivots {
                assert_eq!(reference.row_owner[p.row], p.column);
                assert!(pattern.col_range(p.column).contains(&p.slot));
                assert_eq!(rows[p.slot], p.row);
            }
        }
    }
}

// A = [[p, 0], [a, q]]. The first variable feeds the second equation.
fn triangular([p, a, q]: [f64; 3], rhs: [f64; 2]) -> AcPlan {
    let columns = CachedSymbolic::for_columns(2, vec![0, 2, 3], vec![0, 1, 1]).unwrap();
    let mut equations = ComplexEquationSystem::new(2);
    equations.rhs = DVector::from_iterator(2, rhs.map(Complex64::from));
    AcPlan {
        equations,
        scalar: Some(ScalarPlan::compile(columns.pattern()).unwrap()),
        columns,
        base: vec![p.into(), a.into(), q.into()],
        reactive_slots: vec![],
        bjts: vec![],
    }
}

#[test]
fn a_disappearing_pivot_fails_only_at_the_singular_frequency() {
    let mut plan = triangular([0., 2., 1.], [1., 2.]);
    plan.reactive_slots = vec![(0, 1.)];
    let mut workspace = SparseSolver::default();
    for omega in [1., 0., 2.] {
        let result = plan.solve(omega, &mut workspace);
        if omega == 0. {
            assert!(matches!(result, Err(SpicError::SingularMatrix)));
        } else {
            let x = -Complex64::i() / omega;
            assert_eq!(result.unwrap().as_slice(), [x, 2. - 2. * x]);
        }
    }
}

#[test]
fn guard_and_residual_failures_retry_the_original_numeric_solve() {
    for mut plan in [
        triangular([1e-20, 1., 1.], [1e-20, 2.]),   // weak pivot
        triangular([0.25, 1., 1.], [f64::MAX, 0.]), // overflow
        triangular([4., 1., 1.], [f64::from_bits(1), 0.]), // lost quotient
        // A finite result [1e-200, 0] would miss the second equation.
        // Its product underflows before the full-scale residual check.
        triangular([1., 1e-200, 1e-200], [1e-200, 0.]),
    ] {
        take_factorization_counts();
        let solve = |plan: &AcPlan| {
            plan.solve(0., &mut SparseSolver::default())
                .map_err(|err| err.to_string())
        };
        let actual = solve(&plan);
        assert_eq!(take_factorization_counts(), (0, 1));
        plan.scalar = None;
        assert_eq!(actual, solve(&plan));
    }
}
