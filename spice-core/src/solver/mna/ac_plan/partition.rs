//! Test-only block forward substitution on the active compiled AC pattern.
//! The caller supplies the private Rayon pool for parallel runs.

use super::*;
use crate::solver::sparse_solver::blocks;
use rayon::prelude::*;

pub(super) struct PartitionPlan<'a> {
    plan: &'a AcPlan,
    levels: Vec<Level>,
}

#[derive(Default)]
struct Level {
    scalars: Vec<Entry>,
    blocks: Vec<Block>,
    // Contributions from this level to equations in subsequent levels.
    updates: Vec<Entry>,
}

struct Entry {
    row: usize,
    column: usize,
    slot: usize,
}

struct Block {
    rows: Vec<usize>,
    columns: Vec<usize>,
    slots: Vec<usize>,
    symbolic: CachedSymbolic,
}

impl<'a> PartitionPlan<'a> {
    pub(super) fn compile(plan: &'a AcPlan) -> Option<Self> {
        let pattern = plan.columns.profile_pattern();
        let partition = blocks::analyze(pattern)?;
        // Ideal voltage constraints often match off the diagonal. Invert
        // the matching to find the equations belonging to each set of columns.
        let mut equation = vec![0; pattern.ncols()];
        for (row, column) in partition.row_owner.into_iter().enumerate() {
            equation[column] = row;
        }
        let mut local = vec![None; pattern.nrows()];
        let mut levels = Vec::with_capacity(partition.levels.len());
        for group in partition.levels {
            let mut level = Level::default();
            for columns in group {
                if let &[column] = columns.as_slice() {
                    for slot in pattern.col_range(column) {
                        let row = pattern.row_idx()[slot];
                        let entry = Entry { row, column, slot };
                        if row == equation[column] {
                            level.scalars.push(entry);
                        } else {
                            level.updates.push(entry);
                        }
                    }
                    continue;
                }

                // Both axes retain global order inside the block, so local
                // CSC rows remain sorted. Clear only this block's row map.
                let mut rows: Vec<_> = columns.iter().map(|&c| equation[c]).collect();
                rows.sort_unstable();
                for (i, &row) in rows.iter().enumerate() {
                    local[row] = Some(i);
                }
                let mut starts = vec![0];
                let mut indices = Vec::new();
                let mut slots = Vec::new();
                for &column in &columns {
                    for slot in pattern.col_range(column) {
                        let row = pattern.row_idx()[slot];
                        if let Some(index) = local[row] {
                            indices.push(index);
                            slots.push(slot);
                        } else {
                            level.updates.push(Entry { row, column, slot });
                        }
                    }
                    starts.push(slots.len());
                }
                for &row in &rows {
                    local[row] = None;
                }
                let symbolic = CachedSymbolic::for_columns(columns.len(), starts, indices).ok()?;
                level.blocks.push(Block {
                    rows,
                    columns,
                    slots,
                    symbolic,
                });
            }
            levels.push(level);
        }
        Some(Self { plan, levels })
    }

    pub(super) fn block_counts(&self) -> (usize, usize, usize) {
        let mut count = 0;
        let mut largest = 0;
        for level in &self.levels {
            count += level.scalars.len() + level.blocks.len();
            if !level.scalars.is_empty() {
                largest = largest.max(1);
            }
            for block in &level.blocks {
                largest = largest.max(block.columns.len());
            }
        }
        (self.levels.len(), count, largest)
    }

    pub(super) fn solve(&self, omega: f64, parallel: bool) -> Result<DVector<Complex64>> {
        let values = self.plan.coefficients(omega)?;
        if values.contains(&Complex64::ZERO) {
            return Err(SpicError::Solver(
                "AC block pattern has inactive slots".into(),
            ));
        }
        let point = Point {
            plan: self.plan,
            values: &values,
        };

        // Factor once per frequency. Keep these numerical factors for the
        // original-equation refinement solves as well as the first RHS.
        let mut factors = Vec::with_capacity(self.levels.len());
        for level in &self.levels {
            let results = level.map_blocks(parallel, |_, block| {
                let local: Vec<_> = block.slots.iter().map(|&i| values[i]).collect();
                block.symbolic.factor_ac(&local)
            });
            // Inspect errors in block order even when workers finish out of order.
            factors.push(results.into_iter().collect::<Result<Vec<_>>>()?);
        }

        solve_ac_verified(&point, |rhs| {
            let mut remaining = rhs.clone();
            let mut solution = DVector::zeros(rhs.len());
            for (level, solves) in self.levels.iter().zip(&factors) {
                let scalar = |e: &Entry| divide(remaining[e.row], values[e.slot]);
                if parallel && level.scalars.len() >= 1024 {
                    let results: Vec<_> = level
                        .scalars
                        .par_iter()
                        .with_min_len(256)
                        .map(scalar)
                        .collect();
                    for (entry, value) in level.scalars.iter().zip(results) {
                        solution[entry.column] = value;
                    }
                } else {
                    for entry in &level.scalars {
                        solution[entry.column] = scalar(entry);
                    }
                }
                let results = level.map_blocks(parallel, |i, block| {
                    let local = DVector::from_iterator(
                        block.rows.len(),
                        block.rows.iter().map(|&row| remaining[row]),
                    );
                    solves[i](&local)
                });
                for (block, result) in level.blocks.iter().zip(results) {
                    for (&column, &value) in block.columns.iter().zip(result.iter()) {
                        solution[column] = value;
                    }
                }
                // Several blocks can feed the same equation. Apply these
                // updates in fixed order after the level has joined.
                for e in &level.updates {
                    remaining[e.row] -= values[e.slot] * solution[e.column];
                }
            }
            Ok(solution)
        })
    }
}

impl Level {
    fn map_blocks<T: Send>(
        &self,
        parallel: bool,
        f: impl Fn(usize, &Block) -> T + Send + Sync,
    ) -> Vec<T> {
        if parallel && self.blocks.len() > 1 {
            self.blocks
                .par_iter()
                .enumerate()
                .map(|(i, block)| f(i, block))
                .collect()
        } else {
            self.blocks
                .iter()
                .enumerate()
                .map(|(i, block)| f(i, block))
                .collect()
        }
    }
}

// Normalize before complex division so squaring the pivot neither
// overflows nor underflows. The inactive-slot check excludes zero pivots.
fn divide(rhs: Complex64, pivot: Complex64) -> Complex64 {
    if pivot.im == 0. {
        return rhs / pivot.re;
    }
    let scale = pivot.re.abs().max(pivot.im.abs());
    (rhs / scale) / (pivot / scale)
}

#[test]
fn matched_source_drives_scalars_and_noncontiguous_blocks_in_parallel() {
    // Allocate both arms' input nodes before their output nodes. Each
    // arm spans nonadjacent columns. The drive owns an off-diagonal row
    // and all the loads feed the same final source current equation.
    let mut circuit = Circuit::new("common voltage drive");
    let input = circuit.get_or_create_node("in");
    circuit.add_element(Box::new(VoltageSource::ac("V1", input, 0, 1., 17.)));
    let a = circuit.get_or_create_node("a");
    let b = circuit.get_or_create_node("b");
    for (first, label) in [(a, "a"), (b, "b")] {
        let last = circuit.get_or_create_node(&format!("{label}2"));
        circuit.add_element(Box::new(Resistor::new(
            format!("R{label}1"),
            input,
            first,
            1e3,
        )));
        circuit.add_element(Box::new(Resistor::new(
            format!("R{label}2"),
            first,
            last,
            2e3,
        )));
        circuit.add_element(Box::new(Capacitor::new(format!("C{label}"), last, 0, 4e-9)));
    }
    for i in 0..1024 {
        let pin = circuit.get_or_create_node(&format!("n{i}"));
        circuit.add_element(Box::new(Resistor::new(format!("R{i}"), input, pin, 1e3)));
        circuit.add_element(Box::new(Capacitor::new(format!("C{i}"), pin, 0, 1e-8)));
    }
    let plan = AcPlan::compile(&circuit).unwrap();
    let blocks = PartitionPlan::compile(&plan).unwrap();
    assert_eq!(blocks.block_counts(), (3, 1024 + 2 + 2, 2));
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(3)
        .build()
        .unwrap();
    for omega in [0., 1e5, 1e9] {
        let reference = plan.solve(omega, &mut SparseSolver::default()).unwrap();
        let serial = blocks.solve(omega, false).unwrap();
        let parallel = pool.install(|| blocks.solve(omega, true)).unwrap();
        assert_eq!(serial, parallel);
        for (x, y) in serial.iter().zip(reference.iter()) {
            assert!((x - y).norm() <= 1e-11 * (1. + y.norm()));
        }
    }
}

#[test]
fn inactive_slots_and_singular_numeric_blocks_decline() {
    let mut plan = AcPlan {
        equations: ComplexEquationSystem::new(2),
        columns: CachedSymbolic::for_columns(2, vec![0, 2, 4], vec![0, 1, 0, 1]).unwrap(),
        base: vec![Complex64::ONE; 4],
        reactive_slots: vec![],
    };
    // Full structural rank does not certify two identical numeric rows.
    plan.equations.rhs[0] = Complex64::ONE;
    let singular = PartitionPlan::compile(&plan).unwrap();
    assert!(singular.solve(1., false).is_err());
    for (imag, c, omega) in [(0., 1., 0.), (-1., 1., 1.), (0., 1e-9, f64::from_bits(1))] {
        plan.base[0] = Complex64::new(0., imag);
        plan.reactive_slots = vec![(0, c)];
        // This point is solvable after eliminating the zero. Using this
        // partition would silently change the active factorization pattern.
        assert!(plan.solve(omega, &mut SparseSolver::default()).is_ok());
        let error = PartitionPlan::compile(&plan)
            .unwrap()
            .solve(omega, false)
            .unwrap_err();
        assert!(error.to_string().contains("inactive slots"));
    }
}

#[test]
fn singleton_pivots_do_not_square_unscaled_magnitudes() {
    for scale in [1e-200, 1e200] {
        let pivot = Complex64::new(scale, -scale);
        assert_eq!(divide(pivot, pivot), Complex64::ONE);
    }
}
