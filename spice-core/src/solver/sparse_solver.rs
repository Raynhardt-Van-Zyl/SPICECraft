use faer::linalg::solvers::Solve;
use faer::sparse::linalg::solvers::{Lu, SymbolicLu};
use faer::sparse::{CreationError, SparseColMat, Triplet};
use faer::traits::ComplexField;
use faer::Col;
use nalgebra::{DMatrix, DVector};
use num_complex::Complex64;

#[derive(Debug, Clone)]
pub struct SparseSolver {
    n: usize,
    pattern: Vec<usize>,
    symbolic_real: Option<SymbolicLu<usize>>,
    symbolic_complex: Option<SymbolicLu<usize>>,
}

impl SparseSolver {
    pub fn new(n: usize) -> Self {
        Self {
            n,
            pattern: Vec::new(),
            symbolic_real: None,
            symbolic_complex: None,
        }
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

        let n = matrix.nrows();
        self.n = n;

        if n == 0 {
            return Ok(DVector::zeros(0));
        }

        self.solve_real_entries(n, iter_dense_entries(matrix), rhs)
    }

    pub fn solve_complex_dense(
        &mut self,
        matrix: &DMatrix<Complex64>,
        rhs: &DVector<Complex64>,
    ) -> crate::Result<DVector<Complex64>> {
        if matrix.nrows() != matrix.ncols() {
            return Err(crate::SpicError::SingularMatrix);
        }

        let n = matrix.nrows();
        self.n = n;

        if n == 0 {
            return Ok(DVector::zeros(0));
        }

        self.solve_complex_entries(n, iter_dense_entries(matrix), rhs)
    }

    pub fn invalidate(&mut self) {
        self.n = 0;
        self.pattern.clear();
        self.symbolic_real = None;
        self.symbolic_complex = None;
    }

    pub fn n(&self) -> usize {
        self.n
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
        if n == 0 {
            self.n = n;
            return Ok(DVector::zeros(0));
        }
        let solve = self.factor_real_entries(n, entries)?;
        Ok(solve(rhs))
    }

    /// Keep the numeric LU local to a single real solve and its corrections.
    pub(super) fn factor_real_entries<I>(
        &mut self,
        n: usize,
        entries: I,
    ) -> crate::Result<impl Fn(&DVector<f64>) -> DVector<f64>>
    where
        I: IntoIterator<Item = (usize, usize, f64)>,
    {
        self.n = n;
        self.factor_sparse_entries(n, entries, false)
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
        if n == 0 {
            self.n = n;
            return Ok(DVector::zeros(0));
        }
        let solve = self.factor_complex_entries(n, entries)?;
        Ok(solve(rhs))
    }

    pub(super) fn factor_complex_entries<I>(
        &mut self,
        n: usize,
        entries: I,
    ) -> crate::Result<impl Fn(&DVector<Complex64>) -> DVector<Complex64>>
    where
        I: IntoIterator<Item = (usize, usize, Complex64)>,
    {
        self.n = n;
        self.factor_sparse_entries(n, entries, true)
    }

    fn factor_sparse_entries<T, I>(
        &mut self,
        n: usize,
        entries: I,
        complex: bool,
    ) -> crate::Result<impl Fn(&DVector<T>) -> DVector<T>>
    where
        T: ComplexField + num_traits::Zero + Copy + PartialEq + nalgebra::Scalar,
        I: IntoIterator<Item = (usize, usize, T)>,
    {
        let (sparse, pattern) = build_sparse_matrix(n, n, entries)?;
        if pattern.is_empty() {
            return Err(crate::SpicError::SingularMatrix);
        }

        if self.pattern != pattern {
            self.pattern = pattern;
            if complex {
                self.symbolic_complex =
                    Some(SymbolicLu::try_new(sparse.symbolic()).map_err(map_faer_error)?);
            } else {
                self.symbolic_real =
                    Some(SymbolicLu::try_new(sparse.symbolic()).map_err(map_faer_error)?);
            }
        }

        let lu = if complex {
            let symbolic = self
                .symbolic_complex
                .clone()
                .ok_or_else(|| crate::SpicError::Solver("missing symbolic LU".into()))?;
            Lu::try_new_with_symbolic(symbolic, sparse.as_ref()).map_err(map_lu_error)?
        } else {
            let symbolic = self
                .symbolic_real
                .clone()
                .ok_or_else(|| crate::SpicError::Solver("missing symbolic LU".into()))?;
            Lu::try_new_with_symbolic(symbolic, sparse.as_ref()).map_err(map_lu_error)?
        };

        Ok(move |rhs: &DVector<T>| {
            let rhs_col = Col::from_fn(rhs.len(), |i| rhs[i]);
            let solution = lu.solve(rhs_col.as_ref());
            DVector::from_iterator(solution.nrows(), (0..solution.nrows()).map(|i| solution[i]))
        })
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
) -> crate::Result<(SparseColMat<usize, T>, Vec<usize>)>
where
    T: ComplexField + num_traits::Zero + Copy + PartialEq,
    I: IntoIterator<Item = (usize, usize, T)>,
{
    let mut triplets: Vec<Triplet<usize, usize, T>> = entries
        .into_iter()
        .filter_map(|(row, col, value)| {
            if value == T::zero() {
                None
            } else {
                Some(Triplet::new(row, col, value))
            }
        })
        .collect();

    triplets.sort_unstable_by_key(|triplet| (triplet.col, triplet.row));

    let pattern = triplets
        .iter()
        .map(|triplet| triplet.row * ncols + triplet.col)
        .collect();

    let sparse = SparseColMat::<usize, T>::try_new_from_triplets(nrows, ncols, &triplets)
        .map_err(map_creation_error)?;

    Ok((sparse, pattern))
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
