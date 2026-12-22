//! Forward substitution for compiled AC patterns with only singleton blocks.

use super::{divide, solve_ac_verified, Complex64, DVector, Point, Result, SpicError};
use faer::sparse::SymbolicSparseColMatRef;

pub(super) struct ScalarPlan {
    pivots: Vec<Pivot>,
}

#[derive(Clone, Copy)]
struct Pivot {
    row: usize,
    column: usize,
    slot: usize,
}

impl ScalarPlan {
    /// A row with one remaining column forces that match. Removing the
    /// column exposes the next level of singleton blocks. If this stalls,
    /// some block needs a coupled solve, so retain the ordinary LU path.
    pub(super) fn compile(pattern: SymbolicSparseColMatRef<'_, usize>) -> Option<Self> {
        let n = pattern.ncols();
        if pattern.nrows() != n {
            return None;
        }
        // XOR lets us recover the sole remaining column and its CSC slot
        // without storing a second, row-oriented copy of the pattern.
        let mut rows = vec![(0usize, 0usize, 0usize); n];
        for column in 0..n {
            for slot in pattern.col_range(column) {
                let (count, col, index) = &mut rows[pattern.row_idx()[slot]];
                *count += 1;
                *col ^= column;
                *index ^= slot;
            }
        }
        let mut pivots = Vec::with_capacity(n);
        for (row, &(count, column, slot)) in rows.iter().enumerate() {
            if count == 1 {
                pivots.push(Pivot { row, column, slot });
            }
        }
        let mut start = 0;
        while start < pivots.len() {
            let end = pivots.len();
            // Keep the block prototype's order when several independent
            // columns update the same later equation.
            pivots[start..end].sort_unstable_by_key(|pivot| pivot.column);
            for i in start..end {
                let pivot = pivots[i];
                for slot in pattern.col_range(pivot.column) {
                    if slot == pivot.slot {
                        continue;
                    }
                    let row = pattern.row_idx()[slot];
                    let (count, column, index) = &mut rows[row];
                    if *count <= 1 {
                        return None; // two equations would claim the same column
                    }
                    *count -= 1;
                    *column ^= pivot.column;
                    *index ^= slot;
                    if *count == 1 {
                        pivots.push(Pivot {
                            row,
                            column: *column,
                            slot: *index,
                        });
                    }
                }
            }
            start = end;
        }
        (pivots.len() == n).then_some(Self { pivots })
    }

    pub(super) fn solve(&self, point: &Point<'_>) -> Result<DVector<Complex64>> {
        let pattern = point.plan.columns.pattern();
        solve_ac_verified(point, |rhs| {
            let mut remaining = rhs.clone();
            let mut solution = DVector::zeros(rhs.len());
            for &Pivot { row, column, slot } in &self.pivots {
                let pivot = point.values[slot];
                let scale = pivot.re.abs().max(pivot.im.abs());
                if !scale.is_normal() {
                    return Err(SpicError::SingularMatrix);
                }
                let x = divide(remaining[row], pivot);
                if !x.is_finite() || (x == Complex64::ZERO && remaining[row] != Complex64::ZERO) {
                    return Err(SpicError::SingularMatrix);
                }
                solution[column] = x;
                for i in pattern.col_range(column) {
                    let a = point.values[i];
                    if i == slot || a == Complex64::ZERO {
                        continue;
                    }
                    // Defer to pivoted LU when the forced pivot is tiny
                    // relative to another active entry in this column.
                    if scale < f64::EPSILON * a.re.abs().max(a.im.abs()) {
                        return Err(SpicError::SingularMatrix);
                    }
                    remaining[pattern.row_idx()[i]] -= a * x;
                }
            }
            Ok(solution)
        })
    }
}

#[cfg(test)]
mod tests;
