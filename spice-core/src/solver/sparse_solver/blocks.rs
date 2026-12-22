//! Structural block triangular form for experiments on compiled AC sweeps.
use super::structural_rank::matching;
use faer::sparse::SymbolicSparseColMatRef;

#[derive(Debug)]
pub(crate) struct BlockPattern {
    /// Original column matched to each original equation row.
    pub(crate) row_owner: Vec<usize>,
    /// Solve levels in order. Blocks within a level are independent and
    /// ordered by their smallest column. Each block lists sorted columns.
    pub(crate) levels: Vec<Vec<Vec<usize>>>,
}

/// Every structural entry (row, col) gives a dependency col → row_owner[row].
/// Use the whole pattern even when a coefficient vanishes at some frequency.
/// Numerical singularities must still be checked by the solver at each point.
pub(crate) fn analyze(pattern: SymbolicSparseColMatRef<'_, usize>) -> Option<BlockPattern> {
    let row_owner = matching(pattern)?;
    let (block_of, count) = components(pattern, &row_owner);
    let mut members = vec![Vec::new(); count];
    for (col, &block) in block_of.iter().enumerate() {
        members[block].push(col);
    }

    // Tarjan numbers sinks first. Propagating the longest path from each
    // source in reverse order puts every block in its earliest ready level.
    let mut depth = vec![0; count];
    for (block, columns) in members.iter().enumerate().rev() {
        for &col in columns {
            for &row in pattern.row_idx_of_col_raw(col) {
                let next = block_of[row_owner[row]];
                if next != block {
                    debug_assert!(next < block);
                    depth[next] = depth[next].max(depth[block] + 1);
                }
            }
        }
    }

    // Visit each component at its smallest original column. This also gives
    // a stable order for unrelated components without sorting the graph.
    let mut levels = vec![Vec::new(); depth.iter().max().map_or(0, |d| d + 1)];
    for block in block_of {
        if !members[block].is_empty() {
            levels[depth[block]].push(std::mem::take(&mut members[block]));
        }
    }
    Some(BlockPattern { row_owner, levels })
}

// Iterative Tarjan search. Read edges in place from the CSC pattern, keeping
// O(n) extra state even for a dense block or a circuit with a long chain.
fn components(pattern: SymbolicSparseColMatRef<'_, usize>, owner: &[usize]) -> (Vec<usize>, usize) {
    let n = owner.len();
    let mut index = vec![n; n];
    let mut low = vec![0; n];
    let mut block_of = vec![n; n];
    let mut active = Vec::new();
    let mut frames = Vec::new();
    let mut discovered = 0;
    let mut count = 0;
    for root in 0..n {
        if index[root] != n {
            continue;
        }
        frames.push((root, 0));
        while let Some((col, edge)) = frames.last_mut() {
            let col = *col;
            if index[col] == n {
                index[col] = discovered;
                low[col] = discovered;
                discovered += 1;
                active.push(col);
            }
            if let Some(&row) = pattern.row_idx_of_col_raw(col).get(*edge) {
                *edge += 1;
                let next = owner[row];
                if index[next] == n {
                    frames.push((next, 0));
                } else if block_of[next] == n {
                    // An edge into an already completed component cannot
                    // connect this search path back to an active vertex.
                    low[col] = low[col].min(index[next]);
                }
                continue;
            }

            frames.pop();
            if low[col] == index[col] {
                loop {
                    let member = active.pop().expect("the root is still on the active stack");
                    block_of[member] = count;
                    if member == col {
                        break;
                    }
                }
                count += 1;
            }
            if let Some(&(parent, _)) = frames.last() {
                low[parent] = low[parent].min(low[col]);
            }
        }
    }
    (block_of, count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grounded_drive_precedes_independent_loads_then_its_current() {
        // Unknown 0 is the common rail and 4 is the source current. The
        // voltage constraint owns the rail. Its KCL equation needs both
        // loads, one of which couples two nonconsecutive unknowns.
        let starts = [0, 4, 7, 9, 11, 12];
        let rows = [0, 1, 2, 4, 0, 1, 3, 0, 2, 1, 3, 0];
        let pattern = SymbolicSparseColMatRef::new_checked(5, 5, &starts, None, &rows);
        let blocks = analyze(pattern).unwrap();
        assert_eq!((blocks.row_owner[4], blocks.row_owner[0]), (0, 4));
        assert_eq!(
            blocks.levels,
            [vec![vec![0]], vec![vec![1, 3], vec![2]], vec![vec![4]]]
        );
    }

    #[test]
    fn empty_and_rectangular_patterns() {
        let empty = SymbolicSparseColMatRef::new_checked(0, 0, &[0], None, &[]);
        assert!(analyze(empty).unwrap().levels.is_empty());
        let rectangular = SymbolicSparseColMatRef::new_checked(1, 2, &[0, 1, 2], None, &[0, 0]);
        assert!(analyze(rectangular).is_none());
    }

    #[test]
    fn long_chain_and_closing_feedback_edge_use_heap_stacks() {
        let n = 32_768;
        let mut starts = vec![0];
        let mut rows = Vec::new();
        for col in 0..n - 1 {
            rows.extend([col, col + 1]);
            starts.push(rows.len());
        }
        for feedback in [false, true] {
            rows.truncate(starts[n - 1]);
            if feedback {
                rows.push(0);
            }
            rows.push(n - 1);
            starts.push(rows.len());
            let pattern = SymbolicSparseColMatRef::new_checked(n, n, &starts, None, &rows);
            let blocks = analyze(pattern).unwrap();
            if feedback {
                assert_eq!(blocks.levels, [vec![(0..n).collect::<Vec<_>>()]]);
            } else {
                assert_eq!(blocks.levels.len(), n);
                for (index, level) in blocks.levels.iter().enumerate() {
                    assert_eq!(level.len(), 1);
                    assert_eq!(level[0], [index]);
                }
            }
            starts.pop();
        }
    }

    #[test]
    fn every_four_by_four_pattern_matches_permutations_and_transitive_closure() {
        // Encode a permutation by selecting one bit from each column.
        let diagonals: Vec<usize> = (0..256)
            .filter_map(|code| {
                let mut selected = 0;
                let mut diagonal = 0;
                for col in 0..4 {
                    let row = (code >> (2 * col)) & 3;
                    selected |= 1 << row;
                    diagonal |= 1 << (4 * col + row);
                }
                (selected == 15).then_some(diagonal)
            })
            .collect();
        assert_eq!(diagonals.len(), 24);
        for mask in 0..(1 << 16) {
            let mut starts = vec![0];
            let mut rows = Vec::new();
            for col in 0..4 {
                rows.extend((0..4).filter(|&row| mask & (1 << (4 * col + row)) != 0));
                starts.push(rows.len());
            }
            let pattern = SymbolicSparseColMatRef::new_checked(4, 4, &starts, None, &rows);
            let possible = diagonals.iter().any(|&p| mask & p == p);
            let result = analyze(pattern);
            assert_eq!(result.is_some(), possible, "mask {mask:04x}");
            if let Some(blocks) = result {
                check_partition(pattern, &blocks);
            }
        }
    }

    fn check_partition(pattern: SymbolicSparseColMatRef<'_, usize>, plan: &BlockPattern) {
        let mut owners = plan.row_owner.clone();
        owners.sort_unstable();
        assert_eq!(owners, [0, 1, 2, 3]);
        for (row, &col) in plan.row_owner.iter().enumerate() {
            assert!(pattern.row_idx_of_col_raw(col).contains(&row));
        }

        // Compute reachability independently with Warshall's algorithm.
        let mut reach = [0_usize; 4];
        for (col, reachable) in reach.iter_mut().enumerate() {
            for &row in pattern.row_idx_of_col_raw(col) {
                *reachable |= 1 << plan.row_owner[row];
            }
        }
        for via in 0..4 {
            let through = reach[via];
            for reachable in &mut reach {
                if *reachable & (1 << via) != 0 {
                    *reachable |= through;
                }
            }
        }

        let mut position = [None; 4];
        for (depth, level) in plan.levels.iter().enumerate() {
            assert!(!level.is_empty());
            assert!(level.windows(2).all(|pair| pair[0][0] < pair[1][0]));
            for (id, block) in level.iter().enumerate() {
                assert!(!block.is_empty());
                assert!(block.windows(2).all(|pair| pair[0] < pair[1]));
                for &col in block {
                    assert!(position[col].replace((depth, id)).is_none());
                }
            }
        }
        let position = position.map(Option::unwrap);
        for a in 0..4 {
            let mut earliest = 0;
            for b in 0..4 {
                let ab = reach[a] & (1 << b) != 0;
                let ba = reach[b] & (1 << a) != 0;
                assert_eq!(position[a] == position[b], ab && ba);
                if ba && !ab {
                    earliest = earliest.max(position[b].0 + 1);
                }
            }
            assert_eq!(position[a].0, earliest);
        }
    }
}
