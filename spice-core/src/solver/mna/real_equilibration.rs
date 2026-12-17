use super::real_residual::binary_parts;
use crate::{stamping::EquationSystem, Result, SpicError};

const FRACTION_BITS: u32 = 52;
const FRACTION_MASK: u64 = (1_u64 << FRACTION_BITS) - 1;
const SIGN_BIT: u64 = 1_u64 << 63;
const MIN_NORMAL_EXPONENT: i32 = -1022;
const MIN_EXPONENT: i32 = -1074;
const MAX_EXPONENT: i32 = 1023;

pub(super) fn validate_system(equations: &EquationSystem) -> Result<()> {
    let size = equations.num_nodes;
    if equations.rhs.len() != size {
        return Err(SpicError::Solver(format!(
            "DC matrix has {size} equations but {} right-hand-side values",
            equations.rhs.len()
        )));
    }

    for (row, column, value) in equations.sparse_entries() {
        if row >= size || column >= size {
            return Err(SpicError::Solver(format!(
                "DC matrix entry ({row}, {column}) is outside its {size} by {size} dimensions"
            )));
        }
        if !value.is_finite() {
            return Err(SpicError::Solver(
                "DC matrix contains non-finite values".into(),
            ));
        }
    }
    if equations.rhs.iter().any(|value| !value.is_finite()) {
        return Err(SpicError::Solver(
            "DC right-hand side contains non-finite values".into(),
        ));
    }
    Ok(())
}

pub(super) fn equilibrate(equations: &EquationSystem) -> Option<EquationSystem> {
    let mut ranges = vec![RowRange::default(); equations.num_nodes];
    for (range, &rhs) in ranges.iter_mut().zip(&equations.rhs) {
        range.include(rhs);
    }
    for (row, _, coefficient) in equations.sparse_entries() {
        let range = &mut ranges[row];
        if let Some(exponent) = range.include(coefficient) {
            range.largest_coefficient = range.largest_coefficient.max(Some(exponent));
        }
    }

    let shifts = ranges.iter().map(RowRange::shift).collect::<Vec<_>>();
    if shifts.iter().all(|&shift| shift == 0) {
        return None;
    }

    // Scale the stamped values exactly. A retry must retain small coefficients
    // even in rows with very large coefficients or an extreme right-hand side.
    let mut scaled = equations.clone();
    for (&(row, _), value) in &mut scaled.matrix_entries {
        *value = shift_exactly(*value, shifts[row])?;
    }
    for (value, shift) in scaled.rhs.iter_mut().zip(shifts) {
        *value = shift_exactly(*value, shift)?;
    }
    Some(scaled)
}

#[derive(Clone)]
struct RowRange {
    largest_coefficient: Option<i32>,
    minimum_shift: i32,
    maximum_shift: i32,
}

impl Default for RowRange {
    fn default() -> Self {
        Self {
            largest_coefficient: None,
            minimum_shift: i32::MIN,
            maximum_shift: i32::MAX,
        }
    }
}

impl RowRange {
    fn include(&mut self, value: f64) -> Option<i32> {
        if value == 0.0 {
            return None;
        }
        let (mantissa, exponent) = binary_parts(value);
        let significand = significand(mantissa);
        let lowest_bit = exponent - FRACTION_BITS as i32 + significand.trailing_zeros() as i32;
        self.minimum_shift = self.minimum_shift.max(MIN_EXPONENT - lowest_bit);
        self.maximum_shift = self.maximum_shift.min(MAX_EXPONENT - exponent);
        Some(exponent)
    }

    fn shift(&self) -> i32 {
        self.largest_coefficient.map_or(0, |exponent| {
            (-exponent).clamp(self.minimum_shift, self.maximum_shift)
        })
    }
}

fn significand(mantissa: f64) -> u64 {
    (mantissa.to_bits() & FRACTION_MASK) | (1_u64 << FRACTION_BITS)
}

pub(super) fn shift_exactly(value: f64, shift: i32) -> Option<f64> {
    if value == 0.0 || shift == 0 {
        return Some(value);
    }
    let (mantissa, exponent) = binary_parts(value);
    let scaled_exponent = exponent + shift;
    let sign = value.to_bits() & SIGN_BIT;
    let bits = if (MIN_NORMAL_EXPONENT..=MAX_EXPONENT).contains(&scaled_exponent) {
        ((scaled_exponent + MAX_EXPONENT) as u64) << FRACTION_BITS
            | (mantissa.to_bits() & FRACTION_MASK)
    } else if (MIN_EXPONENT..MIN_NORMAL_EXPONENT).contains(&scaled_exponent) {
        let dropped = (MIN_NORMAL_EXPONENT - scaled_exponent) as u32;
        let significand = significand(mantissa);
        if significand.trailing_zeros() < dropped {
            return None;
        }
        significand >> dropped
    } else {
        return None;
    };
    Some(f64::from_bits(sign | bits))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        solver::{MNAMatrix, SparseSolver},
        SpicError,
    };
    use proptest::prelude::*;

    #[test]
    fn shifts_include_exact_subnormal_values() {
        let smallest = f64::from_bits(1);
        let odd_subnormal = f64::from_bits(3);
        assert_eq!(shift_exactly(smallest, 52), Some(f64::MIN_POSITIVE));
        assert_eq!(shift_exactly(-f64::MIN_POSITIVE, -52), Some(-smallest));
        assert_eq!(shift_exactly(odd_subnormal, -1), None);
        assert_eq!(shift_exactly(f64::MAX, 1), None);
    }

    #[test]
    fn retry_preserves_all_bits_in_rows_with_widely_separated_coefficients() {
        let mut equations = EquationSystem::new(2);
        equations.add_matrix(0, 0, 1e308);
        equations.add_matrix(0, 1, 1e-12);
        equations.add_rhs(0, -1e100);
        equations.add_matrix(1, 0, 1e-200);
        equations.add_matrix(1, 1, -4e-200);
        equations.add_rhs(1, 2e-198);

        let scaled = equilibrate(&equations).unwrap();
        assert_ne!(
            scaled.matrix_entries[&(0, 0)],
            equations.matrix_entries[&(0, 0)]
        );
        assert_ne!(scaled.rhs[1], equations.rhs[1]);
        for row in 0..2 {
            let original = equations.matrix_entries[&(row, row)];
            let result = scaled.matrix_entries[&(row, row)];
            let shift = binary_parts(result).1 - binary_parts(original).1;
            for column in 0..2 {
                assert_eq!(
                    shift_exactly(scaled.matrix_entries[&(row, column)], -shift),
                    Some(equations.matrix_entries[&(row, column)])
                );
            }
            assert_eq!(
                shift_exactly(scaled.rhs[row], -shift),
                Some(equations.rhs[row])
            );
        }
    }

    #[test]
    fn no_scaling_is_preferred_to_dropping_a_coefficient() {
        let mut equations = EquationSystem::new(2);
        equations.add_matrix(0, 0, f64::MAX);
        equations.add_matrix(0, 1, f64::from_bits(1));
        equations.add_matrix(1, 1, 1.0);
        assert!(equilibrate(&equations).is_none());
    }

    proptest! {
        #[test]
        fn real_backends_verify_finite_candidates_and_preserve_refusals(
            first_exponent in -1070_i32..=1020,
            second_exponent in -1070_i32..=1020,
            x in -4_i32..=4,
            y in -4_i32..=4,
        ) {
            let first = shift_exactly(1.0, first_exponent).unwrap();
            let second = shift_exactly(1.0, second_exponent).unwrap();
            let mut matrix = MNAMatrix::new(2);
            matrix.eq.add_matrix(0, 0, first);
            matrix.eq.add_matrix(0, 1, first);
            matrix.eq.add_rhs(0, f64::from(x + y) * first);
            matrix.eq.add_matrix(1, 0, second);
            matrix.eq.add_matrix(1, 1, -second);
            matrix.eq.add_rhs(1, f64::from(x - y) * second);

            let dense = matrix.eq.dense_matrix().lu().solve(&matrix.eq.rhs)
                .ok_or(SpicError::SingularMatrix);
            let sparse = SparseSolver::new(2)
                .solve_real_entries(2, matrix.eq.sparse_entries(), &matrix.eq.rhs);
            for (initial, verified) in [(dense, matrix.solve_dc()), (sparse, matrix.solve_dc_sparse())] {
                match initial {
                    Ok(candidate) if candidate.iter().all(|value| value.is_finite()) => {
                        let values = verified
                            .map_err(|error| TestCaseError::fail(error.to_string()))?;
                        prop_assert!((values[0] - f64::from(x)).abs() < 1e-12, "{values:?}");
                        prop_assert!((values[1] - f64::from(y)).abs() < 1e-12, "{values:?}");
                    }
                    Ok(_) => {
                        prop_assert!(
                            matches!(&verified, Err(SpicError::Solver(message)) if message.contains("non-finite")),
                            "{verified:?}"
                        );
                    }
                    Err(initial_error) => {
                        let error = verified.err().ok_or_else(|| {
                            TestCaseError::fail("a failed factorization returned a solution")
                        })?;
                        prop_assert_eq!(std::mem::discriminant(&error), std::mem::discriminant(&initial_error));
                        prop_assert_eq!(error.to_string(), initial_error.to_string());
                    }
                }
            }
        }
    }
}
