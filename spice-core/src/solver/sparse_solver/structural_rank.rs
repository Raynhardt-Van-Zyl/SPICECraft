use faer::sparse::SymbolicSparseColMatRef;

/// A nonzero determinant needs a permutation with one stored entry per row
/// and column. Find such a matching before asking faer for a symbolic LU.
/// Numerical singularity still belongs to the factorization and solve.
pub(super) fn full_rank(pattern: SymbolicSparseColMatRef<'_, usize>) -> bool {
    matching(pattern).is_some()
}

/// Return the column assigned to each row of a square pattern.
pub(super) fn matching(pattern: SymbolicSparseColMatRef<'_, usize>) -> Option<Vec<usize>> {
    let n = pattern.ncols();
    if pattern.nrows() != n {
        return None;
    }
    let mut owner = vec![n; n]; // Column matched to each row, or n for free.
    let mut unmatched = Vec::new();
    for col in 0..n {
        let rows = pattern.row_idx_of_col_raw(col);
        if rows.is_empty() {
            return None;
        }
        if let Some(&row) = rows.iter().find(|&&r| owner[r] == n) {
            owner[row] = col;
        } else {
            unmatched.push(col);
        }
    }
    if unmatched.is_empty() {
        return Some(owner);
    }

    // Each remaining column needs an alternating path to a free row.
    // Search iteratively so a long circuit cannot exhaust the call stack.
    let mut seen = vec![n; n];
    let mut queue = Vec::new();
    'augment: for start in unmatched {
        queue.clear();
        // Each entry records a column, the row it owns, and the preceding
        // queue index. The unmatched root owns no row and has no parent.
        queue.push((start, n, n));
        let mut cursor = 0;
        while cursor < queue.len() {
            let col = queue[cursor].0;
            for &row in pattern.row_idx_of_col_raw(col) {
                if owner[row] == n {
                    // Shift the assignments back along the path to the root.
                    let mut free = row;
                    loop {
                        let (column, previous_row, parent) = queue[cursor];
                        owner[free] = column;
                        if cursor == 0 {
                            continue 'augment;
                        }
                        free = previous_row;
                        cursor = parent;
                    }
                }
                if seen[row] != start {
                    seen[row] = start;
                    queue.push((owner[row], row, cursor));
                }
            }
            cursor += 1;
        }
        return None;
    }
    Some(owner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn structural_rank_matches_every_three_by_three_permutation_expansion() {
        let permutations = [
            [0, 1, 2],
            [0, 2, 1],
            [1, 0, 2],
            [1, 2, 0],
            [2, 0, 1],
            [2, 1, 0],
        ];
        for mask in 0..512 {
            let present = |col, row| mask & (1 << (3 * col + row)) != 0;
            let mut starts = vec![0];
            let mut rows = Vec::new();
            for col in 0..3 {
                rows.extend((0..3).filter(|&row| present(col, row)));
                starts.push(rows.len());
            }
            let pattern = SymbolicSparseColMatRef::new_checked(3, 3, &starts, None, &rows);
            let possible = permutations
                .iter()
                .any(|p| p.iter().enumerate().all(|(col, &row)| present(col, row)));
            assert_eq!(full_rank(pattern), possible, "mask {mask:09b}");
        }
    }

    #[test]
    fn final_column_can_require_reassigning_every_previous_row() {
        let n = 4096;
        let mut starts = vec![0];
        let mut rows = Vec::new();
        for col in 0..n - 1 {
            rows.extend([col, col + 1]);
            starts.push(rows.len());
        }
        rows.push(0);
        starts.push(rows.len());
        assert!(full_rank(SymbolicSparseColMatRef::new_checked(
            n, n, &starts, None, &rows
        )));
    }
}
