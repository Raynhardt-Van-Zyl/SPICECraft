use faer::linalg::solvers::Solve;
use faer::sparse::linalg::solvers::{Lu, SymbolicLu};
use faer::sparse::{
    CreationError, SparseColMat, SparseColMatRef, SymbolicSparseColMat, SymbolicSparseColMatRef,
    Triplet,
};
use faer::traits::ComplexField;
use faer::Col;
use nalgebra::{DMatrix, DVector};
use num_complex::Complex64;

#[cfg(test)]
pub(crate) mod blocks;
mod structural_rank;

// Keep counts local to each test thread or private sweep pool.
#[cfg(test)]
thread_local! {
    static SYMBOLIC_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static NUMERIC_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    // The owner plus one handle per live LU created by this thread.
    static FACTORS: std::sync::Arc<()> = std::sync::Arc::new(());
    static PEAK_FACTORS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn take_peak_factors() -> usize {
    PEAK_FACTORS.take()
}

#[cfg(test)]
pub(crate) fn take_factorization_counts() -> (usize, usize) {
    (SYMBOLIC_CALLS.take(), NUMERIC_CALLS.take())
}

#[derive(Debug, Clone)]
pub struct SparseSolver {
    n: usize,
    symbolic: Option<CachedSymbolic>,
}

/// faer analyzes only the index structure. Real and complex solves can
/// share this plan, while each numeric LU must use the current coefficients.
#[derive(Debug, Clone)]
pub(super) struct CachedSymbolic {
    pattern: SymbolicSparseColMat<usize>,
    lu: SymbolicLu<usize>,
}

impl CachedSymbolic {
    /// Compile a sorted, unique set of coordinates, including structural zeros.
    pub(super) fn for_columns(
        n: usize,
        columns: Vec<usize>,
        rows: Vec<usize>,
    ) -> crate::Result<Self> {
        let pattern = SymbolicSparseColMat::new_checked(n, n, columns, None, rows);
        let lu = analyze(pattern.as_ref())?;
        Ok(Self { pattern, lu })
    }

    #[cfg(test)]
    pub(super) fn reanalyze(&self) -> crate::Result<SymbolicLu<usize>> {
        analyze(self.pattern.as_ref())
    }

    #[cfg(any(test, feature = "experimental-ac-scalar"))]
    pub(super) fn pattern(&self) -> SymbolicSparseColMatRef<'_, usize> {
        self.pattern.as_ref()
    }

    pub(super) fn factor_ac(
        &self,
        values: &[Complex64],
    ) -> crate::Result<impl Fn(&DVector<Complex64>) -> DVector<Complex64>> {
        factor_values(
            self.lu.clone(),
            SparseColMatRef::new(self.pattern.as_ref(), values),
        )
        .map(SparseFactor::into_solver)
    }

    pub(super) fn ac_entries<'a>(
        &'a self,
        values: &'a [Complex64],
    ) -> impl Iterator<Item = (usize, usize, Complex64)> + 'a {
        (0..self.pattern.ncols()).flat_map(move |col| {
            self.pattern
                .col_range(col)
                .map(move |i| (self.pattern.row_idx()[i], col, values[i]))
        })
    }

    fn matches(&self, pattern: SymbolicSparseColMatRef<'_, usize>) -> bool {
        // try_new_from_triplets sorts and merges coordinates into compressed columns.
        self.pattern.nrows() == pattern.nrows()
            && self.pattern.ncols() == pattern.ncols()
            && self.pattern.col_ptr() == pattern.col_ptr()
            && self.pattern.row_idx() == pattern.row_idx()
    }
}

impl SparseSolver {
    pub fn new(n: usize) -> Self {
        Self { n, symbolic: None }
    }

    pub fn with_capacity(n: usize) -> Self {
        Self::new(n)
    }

    pub fn solve_dense(
        &mut self,
        matrix: &DMatrix<f64>,
        rhs: &DVector<f64>,
    ) -> crate::Result<DVector<f64>> {
        if matrix.nrows() != matrix.ncols() {
            return Err(crate::SpicError::SingularMatrix);
        }

        self.solve_real_entries(matrix.nrows(), iter_dense_entries(matrix), rhs)
    }

    pub fn solve_complex_dense(
        &mut self,
        matrix: &DMatrix<Complex64>,
        rhs: &DVector<Complex64>,
    ) -> crate::Result<DVector<Complex64>> {
        if matrix.nrows() != matrix.ncols() {
            return Err(crate::SpicError::SingularMatrix);
        }

        self.solve_complex_entries(matrix.nrows(), iter_dense_entries(matrix), rhs)
    }

    pub fn invalidate(&mut self) {
        *self = Self::default();
    }

    pub fn n(&self) -> usize {
        self.n
    }

    #[cfg(test)]
    pub(super) fn cached_symbolic(&self) -> Option<&CachedSymbolic> {
        self.symbolic.as_ref()
    }

    pub fn solve_real_entries<I>(
        &mut self,
        n: usize,
        entries: I,
        rhs: &DVector<f64>,
    ) -> crate::Result<DVector<f64>>
    where
        I: IntoIterator<Item = (usize, usize, f64)>,
    {
        self.solve_entries(n, entries, rhs)
    }

    /// The owned numeric LU is valid only for these exact coefficients.
    pub(super) fn factor_real_entries<I>(
        &mut self,
        n: usize,
        entries: I,
    ) -> crate::Result<SparseFactor<f64>>
    where
        I: IntoIterator<Item = (usize, usize, f64)>,
    {
        self.factor_sparse_entries(n, entries)
    }

    pub fn solve_complex_entries<I>(
        &mut self,
        n: usize,
        entries: I,
        rhs: &DVector<Complex64>,
    ) -> crate::Result<DVector<Complex64>>
    where
        I: IntoIterator<Item = (usize, usize, Complex64)>,
    {
        self.solve_entries(n, entries, rhs)
    }

    pub(super) fn factor_complex_entries<I>(
        &mut self,
        n: usize,
        entries: I,
    ) -> crate::Result<impl Fn(&DVector<Complex64>) -> DVector<Complex64>>
    where
        I: IntoIterator<Item = (usize, usize, Complex64)>,
    {
        self.factor_sparse_entries(n, entries)
            .map(SparseFactor::into_solver)
    }

    fn solve_entries<T, I>(
        &mut self,
        n: usize,
        entries: I,
        rhs: &DVector<T>,
    ) -> crate::Result<DVector<T>>
    where
        T: ComplexField + num_traits::Zero + Copy + PartialEq + nalgebra::Scalar,
        I: IntoIterator<Item = (usize, usize, T)>,
    {
        if rhs.len() != n {
            return Err(crate::SpicError::Solver(format!(
                "sparse matrix has {n} equations but {} right-hand-side values",
                rhs.len()
            )));
        }
        if n == 0 {
            self.invalidate();
            return Ok(DVector::zeros(0));
        }
        let solve = self.factor_sparse_entries(n, entries)?;
        Ok(solve.solve(rhs))
    }

    fn factor_sparse_entries<T, I>(
        &mut self,
        n: usize,
        entries: I,
    ) -> crate::Result<SparseFactor<T>>
    where
        T: ComplexField + num_traits::Zero + Copy + PartialEq + nalgebra::Scalar,
        I: IntoIterator<Item = (usize, usize, T)>,
    {
        let sparse = build_sparse_matrix(n, n, entries)?;
        if sparse.val().is_empty() {
            return Err(crate::SpicError::SingularMatrix);
        }

        let cached = self
            .symbolic
            .as_ref()
            .filter(|entry| entry.matches(sparse.symbolic()));
        let symbolic = match cached {
            Some(entry) => entry.lu.clone(),
            None => analyze(sparse.symbolic())?,
        };
        let solve = factor_values(symbolic.clone(), sparse.as_ref())?;

        // Publish a pattern together with its LU only after both factorizations succeed.
        if cached.is_none() {
            self.symbolic = Some(CachedSymbolic {
                pattern: sparse.into_parts().0,
                lu: symbolic,
            });
        }
        self.n = n;

        Ok(solve)
    }
}

fn analyze(pattern: SymbolicSparseColMatRef<'_, usize>) -> crate::Result<SymbolicLu<usize>> {
    // faer 0.24 can underflow an unsigned elimination count on structurally
    // singular patterns. Check each new pattern once, before symbolic LU.
    if !structural_rank::full_rank(pattern) {
        return Err(crate::SpicError::SingularMatrix);
    }
    #[cfg(test)]
    SYMBOLIC_CALLS.set(SYMBOLIC_CALLS.get() + 1);
    SymbolicLu::try_new(pattern).map_err(map_faer_error)
}

fn factor_values<T>(
    symbolic: SymbolicLu<usize>,
    sparse: SparseColMatRef<'_, usize, T>,
) -> crate::Result<SparseFactor<T>>
where
    T: ComplexField + Copy + nalgebra::Scalar,
{
    #[cfg(test)]
    NUMERIC_CALLS.set(NUMERIC_CALLS.get() + 1);
    let lu = Lu::try_new_with_symbolic(symbolic, sparse).map_err(map_lu_error)?;
    #[cfg(test)]
    let handle = FACTORS.with(|owner| {
        let handle = std::sync::Arc::clone(owner);
        let live = std::sync::Arc::strong_count(owner) - 1;
        PEAK_FACTORS.set(PEAK_FACTORS.get().max(live));
        handle
    });
    Ok(SparseFactor {
        lu,
        #[cfg(test)]
        _lifetime: handle,
    })
}

/// An owned LU for one fixed stamped system.
pub(super) struct SparseFactor<T> {
    lu: Lu<usize, T>,
    #[cfg(test)]
    _lifetime: std::sync::Arc<()>,
}

impl<T: ComplexField + Copy + nalgebra::Scalar> SparseFactor<T> {
    pub(super) fn solve(&self, rhs: &DVector<T>) -> DVector<T> {
        let rhs_col = Col::from_fn(rhs.len(), |i| rhs[i]);
        let solution = self.lu.solve(rhs_col.as_ref());
        DVector::from_iterator(solution.nrows(), (0..solution.nrows()).map(|i| solution[i]))
    }

    fn into_solver(self) -> impl Fn(&DVector<T>) -> DVector<T> {
        move |rhs| self.solve(rhs)
    }
}

#[cfg(any(test, feature = "experimental-dc-batch"))]
impl SparseFactor<f64> {
    /// The caller validates the size of every column before this solve.
    pub(super) fn solve_batch(
        &self,
        columns: &[DVector<f64>],
    ) -> impl Iterator<Item = DVector<f64>> + 'static {
        let mut block = faer::Mat::from_fn(columns[0].len(), columns.len(), |i, j| columns[j][i]);
        self.lu.solve_in_place(block.as_mut());
        (0..block.ncols()).map(move |j| DVector::from_column_slice(block.col_as_slice(j)))
    }
}

impl Default for SparseSolver {
    fn default() -> Self {
        Self::new(0)
    }
}

fn iter_dense_entries<T>(matrix: &DMatrix<T>) -> impl Iterator<Item = (usize, usize, T)> + '_
where
    T: Copy,
{
    (0..matrix.ncols())
        .flat_map(move |col| (0..matrix.nrows()).map(move |row| (row, col, matrix[(row, col)])))
}

fn build_sparse_matrix<T, I>(
    nrows: usize,
    ncols: usize,
    entries: I,
) -> crate::Result<SparseColMat<usize, T>>
where
    T: ComplexField + num_traits::Zero + Copy + PartialEq,
    I: IntoIterator<Item = (usize, usize, T)>,
{
    let triplets: Vec<Triplet<usize, usize, T>> = entries
        .into_iter()
        .filter_map(|(row, col, value)| {
            if value == T::zero() {
                None
            } else {
                Some(Triplet::new(row, col, value))
            }
        })
        .collect();

    SparseColMat::<usize, T>::try_new_from_triplets(nrows, ncols, &triplets)
        .map_err(map_creation_error)
}

fn map_creation_error(error: CreationError) -> crate::SpicError {
    match error {
        CreationError::OutOfBounds { row, col } => crate::SpicError::Solver(format!(
            "failed to build sparse matrix: entry ({row}, {col}) was out of bounds"
        )),
        CreationError::Generic(inner) => {
            crate::SpicError::Solver(format!("failed to build sparse matrix: {inner}"))
        }
    }
}

fn map_faer_error(error: faer::sparse::FaerError) -> crate::SpicError {
    crate::SpicError::Solver(format!("sparse symbolic factorization failed: {error}"))
}

fn map_lu_error(error: faer::sparse::linalg::LuError) -> crate::SpicError {
    match error {
        faer::sparse::linalg::LuError::SymbolicSingular { .. } => crate::SpicError::SingularMatrix,
        faer::sparse::linalg::LuError::Generic(inner) => {
            crate::SpicError::Solver(format!("sparse LU failed: {inner}"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn competing_ideal_branches_are_singular_without_evicting_the_old_pattern() {
        let mut solver = SparseSolver::default();
        let identity = [(0, 0, 1.), (1, 1, 1.), (2, 2, 1.)];
        let rhs = DVector::from_vec(vec![1., 2., 3.]);
        solver.solve_real_entries(3, identity, &rhs).unwrap();
        take_factorization_counts();

        // No empty rows or columns, but the last two columns can only
        // pivot on the same row (two ideal branches from one node to ground).
        let singular = [(0, 0, 1.), (1, 0, 1.), (2, 0, 1.), (0, 1, 1.), (0, 2, 1.)];
        assert!(matches!(
            solver.solve_real_entries(3, singular, &rhs),
            Err(crate::SpicError::SingularMatrix)
        ));
        let complex = |(i, j, value)| (i, j, Complex64::new(value, 0.));
        let rhs = rhs.map(Complex64::from);
        assert!(matches!(
            solver.solve_complex_entries(3, singular.map(complex), &rhs),
            Err(crate::SpicError::SingularMatrix)
        ));
        let solved = solver
            .solve_complex_entries(3, identity.map(complex), &rhs)
            .unwrap();
        assert_eq!(solved, rhs);
        assert_eq!(take_factorization_counts(), (0, 1));
    }

    #[test]
    fn alternating_scalar_types_with_the_same_pattern_refreshes_numeric_values() {
        let mut solver = SparseSolver::default();
        let real = DMatrix::from_row_slice(2, 2, &[2., 1., 0., 3.]);
        let complex = real.map(|x| Complex64::new(x, -2. * x));
        let x = DVector::from_vec(vec![1., -2.]);
        let z = DVector::from_vec(vec![Complex64::new(2., 1.), Complex64::new(1., -3.)]);

        for scale in [1.0, -0.5] {
            let matrix = &real * scale;
            let actual = solver.solve_dense(&matrix, &(&matrix * &x)).unwrap();
            assert!((actual - &x).norm() < 1e-12);
            let actual = solver
                .solve_complex_dense(&complex, &(&complex * &z))
                .unwrap();
            assert!((actual - &z).norm() < 1e-12);
        }
    }

    #[test]
    fn cache_matches_canonical_columns_and_rows_across_changed_patterns() {
        let mut solver = SparseSolver::default();
        let y = DVector::from_vec(vec![1., 2., 3.]);
        // The second matrix moves only a column boundary. The third changes
        // only a row index. All three have four entries in a 3 by 3 system.
        let cases = [
            ([(0, 0), (1, 0), (2, 1), (1, 2)], [1., 4., 2.]),
            ([(0, 0), (1, 1), (2, 1), (1, 2)], [1., 5., 2.]),
            ([(0, 0), (1, 1), (2, 1), (2, 2)], [1., 2., 5.]),
        ];
        for (positions, rhs) in cases {
            let real = positions.map(|(i, j)| (i, j, 1.));
            let matrix = build_sparse_matrix(3, 3, real).unwrap();
            assert!(!solver
                .symbolic
                .as_ref()
                .is_some_and(|cache| cache.matches(matrix.symbolic())));

            // Reversed input and duplicate coordinates produce the same CSC
            // layout. The complex coefficients are twice i times the real ones.
            let imaginary = positions
                .into_iter()
                .rev()
                .flat_map(|(i, j)| [(i, j, Complex64::I); 2]);
            let rhs = DVector::from_row_slice(&rhs);
            let actual = solver
                .solve_complex_entries(3, imaginary, &rhs.map(|v| Complex64::new(0., 2. * v)))
                .unwrap();
            assert_eq!(actual, y.map(Complex64::from));
            assert!(solver.symbolic.as_ref().unwrap().matches(matrix.symbolic()));
            assert_eq!(solver.solve_real_entries(3, real, &rhs).unwrap(), y);
        }
    }

    #[test]
    fn changing_dimensions_or_failing_a_solve_cannot_poison_the_cache() {
        let mut solver = SparseSolver::new(1);
        let rhs = DVector::from_vec(vec![6.]);
        let first = [(0, 0, 2.)];
        assert_eq!(solver.solve_real_entries(1, first, &rhs).unwrap()[0], 3.);

        // Identical coordinates but an empty second row and column.
        let longer = DVector::from_vec(vec![6., 9.]);
        assert!(matches!(
            solver.solve_real_entries(2, first, &longer),
            Err(crate::SpicError::SingularMatrix)
        ));
        assert_eq!(solver.n(), 1);
        assert_eq!(solver.solve_real_entries(1, first, &rhs).unwrap()[0], 3.);

        // Invalid coordinates must be rejected before computing any cache key.
        assert!(solver
            .solve_real_entries(2, [(usize::MAX, 0, 1.)], &longer)
            .is_err());
        let diagonal = [(0, 0, 3.), (1, 1, 9.)];
        assert!(solver.solve_real_entries(2, diagonal, &rhs).is_err());
        let solution = solver.solve_real_entries(2, diagonal, &longer).unwrap();
        assert_eq!(solution.as_slice(), &[2., 1.]);
        assert_eq!(solver.n(), 2);
        solver.invalidate();
        assert_eq!(solver.n(), 0);
        assert!(solver.symbolic.is_none());
        assert_eq!(
            solver.solve_real_entries(2, diagonal, &longer).unwrap(),
            solution
        );
    }

    #[test]
    fn test_sparse_solver_basic() {
        let mut solver = SparseSolver::new(2);

        let matrix = DMatrix::from_vec(2, 2, vec![1.0, -1.0, -1.0, 2.0]);
        let rhs = DVector::from_vec(vec![5.0, 0.0]);

        let solution = solver.solve_dense(&matrix, &rhs).unwrap();

        assert!((solution[0] - 10.0).abs() < 1e-6);
        assert!((solution[1] - 5.0).abs() < 1e-6);
    }

    #[test]
    fn test_sparse_solver_reuse() {
        let mut solver = SparseSolver::new(2);

        let matrix = DMatrix::from_vec(2, 2, vec![1.0, -1.0, -1.0, 2.0]);
        let rhs1 = DVector::from_vec(vec![5.0, 0.0]);
        let rhs2 = DVector::from_vec(vec![10.0, 0.0]);

        let solution1 = solver.solve_dense(&matrix, &rhs1).unwrap();
        let solution2 = solver.solve_dense(&matrix, &rhs2).unwrap();

        assert!((solution1[0] - 10.0).abs() < 1e-6);
        assert!((solution2[0] - 20.0).abs() < 1e-6);
    }

    #[test]
    fn test_sparse_solver_handles_pattern_changes() {
        let mut solver = SparseSolver::new(2);

        let matrix1 = DMatrix::from_vec(2, 2, vec![2.0, 0.0, 0.0, 4.0]);
        let rhs1 = DVector::from_vec(vec![6.0, 8.0]);
        let solution1 = solver.solve_dense(&matrix1, &rhs1).unwrap();

        let matrix2 = DMatrix::from_vec(2, 2, vec![2.0, 1.0, 1.0, 3.0]);
        let rhs2 = DVector::from_vec(vec![1.0, 2.0]);
        let solution2 = solver.solve_dense(&matrix2, &rhs2).unwrap();

        assert!((solution1[0] - 3.0).abs() < 1e-6);
        assert!((solution1[1] - 2.0).abs() < 1e-6);
        assert!((solution2[0] - 0.2).abs() < 1e-6);
        assert!((solution2[1] - 0.6).abs() < 1e-6);
    }

    #[test]
    fn test_sparse_solver_complex() {
        let mut solver = SparseSolver::new(2);

        let matrix = DMatrix::from_vec(
            2,
            2,
            vec![
                Complex64::new(1.0, 0.0),
                Complex64::new(-1.0, 0.0),
                Complex64::new(-1.0, 0.0),
                Complex64::new(2.0, 0.0),
            ],
        );
        let rhs = DVector::from_vec(vec![Complex64::new(5.0, 0.0), Complex64::new(0.0, 0.0)]);

        let solution = solver.solve_complex_dense(&matrix, &rhs).unwrap();

        assert!((solution[0].re - 10.0).abs() < 1e-6);
        assert!((solution[1].re - 5.0).abs() < 1e-6);
    }
}
