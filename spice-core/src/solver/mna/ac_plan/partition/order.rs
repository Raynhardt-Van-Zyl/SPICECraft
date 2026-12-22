//! Repeated dependencies on the block graph are distinct entries in CSC.
use super::*;
use faer::sparse::SymbolicSparseColMatRef;

// Two coupled pairs and one scalar feed another pair and a final scalar.
// Four separate coefficients connect each input pair to the middle pair.
// The direct path to row 7 skips that middle level.
const N: usize = 8;
const A: [[i8; N]; N] = [
    [5, -2, 0, 0, 0, 0, 0, 0],
    [1, 4, 0, 0, 0, 0, 0, 0],
    [0, 0, 6, 1, 0, 0, 0, 0],
    [0, 0, -3, 5, 0, 0, 0, 0],
    [0, 0, 0, 0, 3, 0, 0, 0],
    [1, 2, -1, 1, 2, 4, 1, 0],
    [-1, 3, 1, -1, 0, 1, 5, 0],
    [2, -2, 1, 3, 1, 2, -2, 4],
];
const BLOCK: [usize; N] = [0, 0, 1, 1, 2, 3, 3, 4];
// Map each physical position to the original row or column. Permute the
// axes independently, including interleaved blocks in reverse solve order.
const ORDERS: [[usize; N]; 4] = [
    [0, 1, 2, 3, 4, 5, 6, 7],
    [7, 6, 5, 4, 3, 2, 1, 0],
    [5, 2, 4, 0, 7, 1, 6, 3],
    [1, 4, 3, 6, 2, 7, 0, 5],
];

fn canonical(
    matrix: &[[i8; N]; N],
    rows: [usize; N],
    columns: [usize; N],
) -> (Vec<usize>, Vec<usize>, Vec<Complex64>) {
    // Rebuild in physical column order with sorted, unique row indices.
    let mut starts = vec![0];
    let mut indices = Vec::new();
    let mut values = Vec::new();
    for col in columns {
        for (i, row) in rows.into_iter().enumerate() {
            let a = matrix[row][col];
            if a != 0 {
                indices.push(i);
                values.push(Complex64::new(a.into(), 0.25));
            }
        }
        starts.push(indices.len());
    }
    (starts, indices, values)
}

fn solution(col: usize) -> Complex64 {
    Complex64::new(col as f64 + 1., 3. - 2. * col as f64)
}

#[test]
fn repeated_dependencies_keep_all_coefficients_in_block_order_under_permutation() {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(2)
        .build()
        .unwrap();
    for rows in ORDERS {
        for columns in ORDERS {
            let (starts, indices, base) = canonical(&A, rows, columns);
            let mut equations = ComplexEquationSystem::new(N);
            // Manufacture the RHS in original column order, independently
            // of the CSC layout, matching, and substitution algorithm.
            for (i, row) in rows.into_iter().enumerate() {
                for (col, &a) in A[row].iter().enumerate() {
                    if a != 0 {
                        equations.rhs[i] += Complex64::new(a.into(), 0.25) * solution(col);
                    }
                }
            }
            let plan = AcPlan {
                equations,
                columns: CachedSymbolic::for_columns(N, starts, indices).unwrap(),
                #[cfg(feature = "experimental-ac-scalar")]
                scalar: None,
                base,
                reactive_slots: vec![],
                bjts: vec![],
            };
            let pattern = plan.columns.pattern();
            let graph = blocks::analyze(pattern).unwrap();
            // A different pivot inside a coupled block is a valid matching.
            for (row, &col) in graph.row_owner.iter().enumerate() {
                assert_eq!(BLOCK[rows[row]], BLOCK[columns[col]]);
            }
            let mut groups: [Vec<usize>; 5] = Default::default();
            for (col, original) in columns.into_iter().enumerate() {
                groups[BLOCK[original]].push(col);
            }
            groups[..3].sort_unstable_by_key(|group| group[0]);
            let expected = [
                groups[..3].to_vec(),
                vec![groups[3].clone()],
                vec![groups[4].clone()],
            ];
            assert_eq!(graph.levels, expected, "rows {rows:?}, columns {columns:?}");

            let partition = PartitionPlan::compile(&plan).unwrap();
            assert_eq!(partition.block_counts(), (3, 5, 2));
            let mut used = vec![0; plan.base.len()];
            for (level, groups) in partition.levels.iter().zip(expected) {
                // Update order is block, column, then row. Interleaved
                // columns need not be globally sorted within a level.
                let mut updates = Vec::new();
                for col in groups.into_iter().flatten() {
                    for slot in pattern.col_range(col) {
                        let row = pattern.row_idx()[slot];
                        if BLOCK[rows[row]] != BLOCK[columns[col]] {
                            updates.push((row, col, slot));
                        }
                    }
                }
                let actual: Vec<_> = level
                    .updates
                    .iter()
                    .map(|e| (e.row, e.column, e.slot))
                    .collect();
                assert_eq!(actual, updates, "rows {rows:?}, columns {columns:?}");
                for entry in level.updates.iter().chain(&level.scalars) {
                    used[entry.slot] += 1;
                }
                for block in &level.blocks {
                    for &slot in &block.slots {
                        used[slot] += 1;
                    }
                }
            }
            assert!(used.iter().all(|&count| count == 1));
            let serial = partition.solve(1., false).unwrap();
            let parallel = pool.install(|| partition.solve(1., true)).unwrap();
            assert_eq!(parallel, serial, "rows {rows:?}, columns {columns:?}");
            for (col, original) in columns.into_iter().enumerate() {
                assert!(
                    (serial[col] - solution(original)).norm() < 1e-12,
                    "column {col} in rows {rows:?}, columns {columns:?}"
                );
            }
        }
    }
}

#[test]
fn shared_neighbors_can_destroy_structural_rank_without_empty_rows_or_columns() {
    let mut deficient = A;
    // Rows 0, 1 and 4 now compete for just two columns. Column 4
    // still feeds the later equations, so no axis is empty.
    deficient[4] = [2, -1, 0, 0, 0, 0, 0, 0];
    for rows in ORDERS {
        for columns in ORDERS {
            let (starts, indices, _) = canonical(&deficient, rows, columns);
            let pattern = SymbolicSparseColMatRef::new_checked(N, N, &starts, None, &indices);
            assert!(blocks::analyze(pattern).is_none());
            // Invalid patterns never become a plan for the numerical step.
            assert!(matches!(
                CachedSymbolic::for_columns(N, starts, indices),
                Err(SpicError::SingularMatrix)
            ));
        }
    }
}

#[test]
fn parallel_devices_form_one_dependency_or_cancel_before_partitioning() {
    use crate::parser::parse_netlist;
    use std::fmt::Write;

    // Unlike the repeated block edges above, these two G cards write
    // the same coordinate. Let the actual stamper combine them before
    // the partition sees the sorted, unique pattern.
    for (g1, g2) in [(0.25, 0.5), (0.5, 0.25), (0.25, -0.25)] {
        let mut deck = format!(
            "Vin src 0 AC 1\nRload out 0 4\nG1 out 0 src 0 {g1}\nG2 out 0 src 0 {g2}\n\
             C1 out 0 0.125\nC2 out 0 0.25\n"
        );
        for i in 0..97 {
            writeln!(deck, "R{i} pad{i} 0 1k").unwrap();
        }
        let circuit = parse_netlist(&deck).unwrap();
        let src = circuit.get_node_index("src").unwrap() - 1;
        let out = circuit.get_node_index("out").unwrap() - 1;
        let plan = AcPlan::compile(&circuit).unwrap();
        let partition = PartitionPlan::compile(&plan).unwrap();
        let gain = g1 + g2;
        let dependencies = partition
            .levels
            .iter()
            .flat_map(|level| &level.updates)
            .filter(|e| e.row == out && e.column == src)
            .count();
        assert_eq!(dependencies, usize::from(gain != 0.));
        let load_level = partition
            .levels
            .iter()
            .position(|level| level.scalars.iter().any(|e| e.column == out))
            .unwrap();
        assert_eq!(load_level, usize::from(gain != 0.));
        for omega in [0., 1., 64.] {
            let actual = partition.solve(omega, false).unwrap();
            let expected = -gain / Complex64::new(0.25 + 1e-12, omega * 0.375);
            assert!((actual[out] - expected).norm() < 1e-12);
        }
    }
}
