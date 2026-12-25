use crate::{
    stamping::{ComplexEquationSystem, EquationSystem},
    Result, SpicError,
};
use nalgebra::{ComplexField, DVector};
use num_complex::Complex64;

const RELATIVE_TOLERANCE: f64 = 1e-8;

/// Decompose a finite nonzero binary64 value into a signed mantissa and
/// exponent. Normalizing the significand bits also handles subnormal values.
pub(super) fn binary_parts(value: f64) -> (f64, i32) {
    debug_assert!(value.is_finite() && value != 0.0);
    const SIGN_MASK: u64 = 1 << 63;
    const SIGNIFICAND_MASK: u64 = (1 << 52) - 1;
    const BIAS: i32 = 1023;

    let bits = value.to_bits();
    let exponent_field = ((bits >> 52) & 0x7ff) as i32;
    let significand = bits & SIGNIFICAND_MASK;
    let (significand, exponent) = if exponent_field == 0 {
        let shift = significand.leading_zeros() - 11;
        (
            (significand << shift) & SIGNIFICAND_MASK,
            -1022 - shift as i32,
        )
    } else {
        (significand, exponent_field - BIAS)
    };
    let mantissa = f64::from_bits((bits & SIGN_MASK) | ((BIAS as u64) << 52) | significand);
    (mantissa, exponent)
}

fn power_of_two(exponent: i32) -> f64 {
    debug_assert!(exponent <= 0);
    if exponent >= -1022 {
        f64::from_bits(((exponent + 1023) as u64) << 52)
    } else if exponent >= -1074 {
        f64::from_bits(1 << (exponent + 1074))
    } else {
        0.0
    }
}

#[derive(Clone, Copy)]
struct RowResidual {
    exponent: i32,
    sum: f64,
    correction: f64,
    magnitude: f64,
}

impl Default for RowResidual {
    fn default() -> Self {
        Self {
            exponent: i32::MIN,
            sum: 0.0,
            correction: 0.0,
            magnitude: 0.0,
        }
    }
}

impl RowResidual {
    fn add(&mut self, mantissa: f64, exponent: i32) {
        // Terms beyond even the subnormal range after scaling are negligible
        // relative to the largest term in this row.
        let term = mantissa * power_of_two(exponent - self.exponent);
        self.accumulate(term);
    }

    fn accumulate(&mut self, term: f64) {
        let next = self.sum + term;
        self.correction += if self.sum.abs() >= term.abs() {
            (self.sum - next) + term
        } else {
            (term - next) + self.sum
        };
        self.sum = next;
        self.magnitude += term.abs();
    }

    fn is_small(&self) -> bool {
        (self.sum + self.correction).abs() <= RELATIVE_TOLERANCE * self.magnitude
    }

    fn unscaled(&self) -> Option<f64> {
        super::real_equilibration::shift_exactly(self.sum + self.correction, self.exponent)
    }

    /// Like `unscaled`, but round a result below the normal range. Such a
    /// residual cannot move any other unknown of the correction.
    fn rounded(&self) -> Option<f64> {
        let underflows = self.exponent < 0;
        self.unscaled().or_else(|| {
            underflows.then(|| (self.sum + self.correction) * power_of_two(self.exponent))
        })
    }
}

/// Apply the solver's row test to signed physical currents or voltages,
/// including nonlinear contributions evaluated at a candidate bias.
pub(crate) fn balanced_terms(terms: &[f64]) -> bool {
    if !terms.iter().all(|v| v.is_finite()) {
        return false;
    }
    let parts = || {
        terms
            .iter()
            .copied()
            .filter(|v| *v != 0.0)
            .map(binary_parts)
    };
    let mut row = RowResidual::default();
    for (_, exponent) in parts() {
        row.exponent = row.exponent.max(exponent);
    }
    for (mantissa, exponent) in parts() {
        row.add(mantissa, exponent);
    }
    row.is_small()
}

/// Check a candidate from a validated real system. Pivoting can introduce
/// roundoff in variables fixed by an equation with a single nonzero term,
/// e.g. a grounded source near a zero crossing. Recover that value and apply
/// the same residual test to every row of the original system.
pub(super) fn verify_candidate(
    equations: &EquationSystem,
    solution: &mut DVector<f64>,
) -> Result<()> {
    let Err(error) = verify(equations, solution) else {
        return Ok(());
    };
    if solution.len() != equations.num_nodes || solution.iter().any(|value| !value.is_finite()) {
        return Err(error);
    }

    if recover_constraints(
        equations.rhs.as_slice(),
        equations.sparse_entries(),
        solution.as_mut_slice(),
        0.0,
        |rhs, coefficient| {
            let value = rhs / coefficient;
            value.is_finite().then_some(value)
        },
    ) {
        verify(equations, solution)
    } else {
        Err(error)
    }
}

/// Both dynamic stamps and compiled columns must verify the same equations.
pub(super) trait AcSystem {
    /// Unknowns before this one are node voltages, the rest branch currents.
    fn voltage_unknowns(&self) -> usize;
    fn rhs(&self) -> &DVector<Complex64>;
    fn sparse_entries(&self) -> impl Iterator<Item = (usize, usize, Complex64)> + '_;

    fn correction_entries(&self) -> impl Iterator<Item = (usize, usize, Complex64)> + '_ {
        in_column_order(self.sparse_entries())
    }
}

impl AcSystem for ComplexEquationSystem {
    fn voltage_unknowns(&self) -> usize {
        self.voltage_unknowns()
    }

    fn rhs(&self) -> &DVector<Complex64> {
        &self.rhs
    }

    fn sparse_entries(&self) -> impl Iterator<Item = (usize, usize, Complex64)> + '_ {
        self.sparse_entries()
    }
}

pub(super) fn verify_ac_candidate(
    equations: &impl AcSystem,
    solution: &mut DVector<Complex64>,
) -> Result<()> {
    let Err(error) = verify_ac(equations, solution) else {
        return Ok(());
    };
    if solution.len() != equations.rhs().len() || solution.iter().any(|value| !value.is_finite()) {
        return Err(error);
    }
    if recover_constraints(
        equations.rhs().as_slice(),
        equations.sparse_entries(),
        solution.as_mut_slice(),
        Complex64::ZERO,
        |rhs, coefficient| {
            // Normalize before complex division so the squared norm of a
            // tiny or large coefficient does not underflow or overflow.
            let scale = coefficient.re.abs().max(coefficient.im.abs());
            let value = (rhs / scale) / (coefficient / scale);
            value.is_finite().then_some(value)
        },
    ) {
        verify_ac(equations, solution)
    } else {
        Err(error)
    }
}

// Run only after factorization on a validated system. A repaired candidate
// still has to pass the same full residual check as the original solution.
fn recover_constraints<T: Copy + PartialEq>(
    rhs: &[T],
    entries: impl Iterator<Item = (usize, usize, T)>,
    solution: &mut [T],
    zero: T,
    divide: impl Fn(T, T) -> Option<T>,
) -> bool {
    // Propagate only exact zeros. A nonzero constraint can be recovered
    // directly, but subtracting it from other rows could cause cancellation.
    // Each row enters the queue at most once.
    let mut columns = vec![Vec::new(); rhs.len()];
    let mut rows = vec![Vec::new(); rhs.len()];
    for (row, col, value) in entries {
        if value != zero {
            columns[row].push((col, value));
            rows[col].push(row);
        }
    }
    let mut remaining: Vec<_> = columns.iter().map(Vec::len).collect();
    let mut pending: Vec<_> = (0..rhs.len()).filter(|&i| remaining[i] == 1).collect();
    let mut forced_zero = vec![false; rhs.len()];
    let mut changed = false;
    while let Some(row) = pending.pop() {
        let Some(&(col, coefficient)) = columns[row].iter().find(|&&(col, _)| !forced_zero[col])
        else {
            continue;
        };
        let rhs = rhs[row];
        let Some(value) = divide(rhs, coefficient) else {
            return false;
        };
        if value == zero && rhs != zero {
            return false;
        }
        changed |= solution[col] != value;
        solution[col] = value;
        if rhs != zero {
            continue;
        }
        forced_zero[col] = true;
        for &other_row in &rows[col] {
            remaining[other_row] -= 1;
            if remaining[other_row] == 1 {
                pending.push(other_row);
            }
        }
    }
    changed
}

// A correction becomes the next solve's RHS. Even compensated sums can lose
// different low bits in different hash table orders. Each row has at most
// one entry per column, so sorting by column fixes the order within every
// row. Only pay for this when the original candidate needs refinement.
fn in_column_order<T>(
    entries: impl Iterator<Item = (usize, usize, T)>,
) -> impl Iterator<Item = (usize, usize, T)> {
    let mut entries: Vec<_> = entries.collect();
    entries.sort_unstable_by_key(|&(_, column, _)| column);
    entries.into_iter()
}

fn residual_rows(
    equations: &EquationSystem,
    solution: &DVector<f64>,
    terms: impl Iterator<Item = (usize, usize, f64)>,
) -> Result<Vec<RowResidual>> {
    let n = equations.num_nodes;
    if equations.rhs.len() != n || solution.len() != n {
        return Err(SpicError::Solver(format!(
            "DC solution residual requires {n} right-hand-side and solution entries"
        )));
    }
    if solution.iter().any(|value| !value.is_finite()) {
        return Err(SpicError::Solver(
            "DC solve produced a non-finite solution".into(),
        ));
    }

    let values: Vec<_> = solution
        .iter()
        .map(|&value| (value != 0.0).then(|| binary_parts(value)))
        .collect();
    let mut rows = vec![RowResidual::default(); n];

    // Choose a separate scale for each row using exponents. Forming A_ij x_j
    // at its original scale could overflow or underflow before this check.
    for (row, &rhs) in rows.iter_mut().zip(equations.rhs.iter()) {
        if !rhs.is_finite() {
            return Err(SpicError::Solver(
                "DC solution residual requires a finite right-hand side".into(),
            ));
        }
        if rhs != 0.0 {
            row.exponent = binary_parts(rhs).1;
        }
    }
    for (row, column, coefficient) in equations.sparse_entries() {
        if row >= n || column >= n || !coefficient.is_finite() {
            return Err(SpicError::Solver(format!(
                "DC solution residual has an invalid matrix entry at zero-based index ({row}, {column})"
            )));
        }
        if let Some((_, exponent)) = values[column] {
            if coefficient != 0.0 {
                let product_exponent = binary_parts(coefficient).1 + exponent;
                rows[row].exponent = rows[row].exponent.max(product_exponent);
            }
        }
    }

    for (row, &rhs) in rows.iter_mut().zip(equations.rhs.iter()) {
        if rhs != 0.0 {
            let (mantissa, exponent) = binary_parts(rhs);
            row.add(mantissa, exponent);
        }
    }
    for (row, column, coefficient) in terms {
        if let Some((value, exponent)) = values[column] {
            if coefficient != 0.0 {
                let (coefficient, coefficient_exponent) = binary_parts(coefficient);
                rows[row].add(-coefficient * value, coefficient_exponent + exponent);
            }
        }
    }

    Ok(rows)
}

/// Construct b - Ax for iterative refinement. A correction solve uses the
/// original matrix, so undo each row's power-of-two normalization exactly.
/// If a residual cannot be represented, retain the original solve failure.
pub(super) fn correction_rhs(
    equations: &EquationSystem,
    solution: &DVector<f64>,
) -> Option<DVector<f64>> {
    let terms = in_column_order(equations.sparse_entries());
    let rows = residual_rows(equations, solution, terms).ok()?;
    let mut rhs = DVector::zeros(rows.len());
    for (value, row) in rhs.iter_mut().zip(rows) {
        *value = row.rounded()?;
    }
    Some(rhs)
}

/// Like [`correction_rhs`], but zero where a few roundings of the terms explain
/// what is left of an equation. `None` if they reach 1 uA or 1 uV: such a trial
/// has absurd conductances, and its last digits decide where the charge goes.
pub(super) fn beyond_rounding(
    equations: &EquationSystem,
    solution: &DVector<f64>,
) -> Option<DVector<f64>> {
    const ROUNDINGS: f64 = 8.0 * f64::EPSILON;
    let terms = in_column_order(equations.sparse_entries());
    let rows = residual_rows(equations, solution, terms).ok()?;
    let mut rhs = DVector::zeros(rows.len());
    for (value, row) in rhs.iter_mut().zip(rows) {
        let rounding = ROUNDINGS * row.magnitude;
        // The terms are scaled by a power of two.
        if rounding > 1e-6 * 2f64.powi(row.exponent.saturating_neg()) {
            return None;
        }
        if (row.sum + row.correction).abs() > rounding {
            *value = row.rounded()?;
        }
    }
    Some(rhs)
}

// For ordinary scales we can postpone each row's exact power-of-two shift
// until after summation. Bound solution and RHS exponents to [-400, 400]
// and the sum of the two operand exponents of every product to [-900, 400].
// This admits small off-diagonal conductances in reverse-biased devices.
// A rounded product is below 2^402 and an integer multiple of 2^(e - 52),
// where e is that exponent sum. All intermediate sums and corrections
// stay on the finest such grid, including after cancellation. Even a
// usize-sized row has headroom at the top of this range.
fn ordinary_rows(equations: &EquationSystem, solution: &DVector<f64>) -> Option<Vec<RowResidual>> {
    // This range also excludes the zero/subnormal and nonfinite exponent fields.
    let exponent = |value: f64| ((value.abs().to_bits() >> 52) as i32) - 1023;
    let bounded = |e: i32| (-400..=400).contains(&e);
    let n = equations.num_nodes;
    let x = solution.as_slice();
    if equations.rhs.len() != n
        || x.len() != n
        || x.iter().any(|&v| v != 0.0 && !bounded(exponent(v)))
    {
        return None;
    }

    let mut rows = vec![RowResidual::default(); n];
    for (row, &rhs) in rows.iter_mut().zip(equations.rhs.iter()) {
        if rhs != 0.0 {
            if !bounded(exponent(rhs)) {
                return None;
            }
            row.exponent = exponent(rhs);
            row.sum = rhs;
            row.magnitude = rhs.abs();
        }
    }
    // Use one conservative lower bound for the whole system. It also
    // covers every RHS entry, without adding a field to the row array.
    let mut lowest = -400;
    for (i, j, coefficient) in equations.sparse_entries() {
        let row = rows.get_mut(i)?;
        let value = *x.get(j)?;
        if coefficient != 0.0 && value != 0.0 {
            // The exponent field of a nonfinite coefficient (1024)
            // cannot pass the upper bound even with the smallest x.
            let e = exponent(coefficient);
            let product = e + exponent(value);
            if e == -1023 || !(-900..=400).contains(&product) {
                return None;
            }
            lowest = lowest.min(product);
            row.exponent = row.exponent.max(product);
            row.accumulate(-coefficient * value);
        } else if !coefficient.is_finite() {
            // A zero solution cannot hide an invalid matrix entry.
            return None;
        }
    }
    for row in &mut rows {
        // Moving the row scale through every rounded operation is exact
        // only when even the smallest grid increment stays normal.
        // 2^(lowest - 52 - row.exponent) must be at least 2^-1022.
        if row.exponent > lowest + 970 {
            return None;
        }
        if row.exponent != i32::MIN {
            let scale = f64::from_bits(((1023 - row.exponent) as u64) << 52);
            row.sum *= scale;
            row.correction *= scale;
            row.magnitude *= scale;
        }
    }
    Some(rows)
}

fn verification_rows(
    equations: &EquationSystem,
    solution: &DVector<f64>,
) -> Result<Vec<RowResidual>> {
    // Extreme values and malformed inputs retain the full-range arithmetic
    // and diagnostic ordering. Refinement always uses its own sorted pass.
    match ordinary_rows(equations, solution) {
        Some(rows) => Ok(rows),
        None => residual_rows(equations, solution, equations.sparse_entries()),
    }
}

fn verify(equations: &EquationSystem, solution: &DVector<f64>) -> Result<()> {
    let rows = verification_rows(equations, solution)?;
    // Both sides of |b - Ax| <= tolerance * (|b| + sum |A_ij x_j|) have
    // been divided by the same power of two in each row.
    if let Some(row) = rows.iter().position(|row| !row.is_small()) {
        return Err(SpicError::Solver(format!(
            "DC solution residual is too large in equation {}",
            row + 1
        )));
    }
    Ok(())
}

/// Accumulate both components of each AC equation at a shared row scale. The
/// solver has already validated the matrix entries, dimensions and RHS.
fn ac_residual_rows(
    equations: &impl AcSystem,
    solution: &DVector<Complex64>,
    terms: impl Iterator<Item = (usize, usize, Complex64)>,
) -> Result<Vec<[RowResidual; 2]>> {
    if solution.len() != equations.rhs().len() || solution.iter().any(|value| !value.is_finite()) {
        return Err(SpicError::Solver(
            "AC solve produced an incomplete or non-finite solution".into(),
        ));
    }
    // All four products of the nonzero components of a and x contribute
    // to the same row scale. max(ea + ex) = max(ea) + max(ex), so choose
    // the largest component of each operand before decomposing it.
    let largest_exponent = |v: Complex64| {
        let largest = v.re.abs().max(v.im.abs());
        (largest != 0.).then(|| binary_parts(largest).1)
    };
    let mut rows = vec![[RowResidual::default(); 2]; equations.rhs().len()];
    for ([real, _], &b) in rows.iter_mut().zip(equations.rhs()) {
        if let Some(exponent) = largest_exponent(b) {
            real.exponent = exponent;
        }
    }
    for (row, column, a) in equations.sparse_entries() {
        if let (Some(ea), Some(ex)) = (largest_exponent(a), largest_exponent(solution[column])) {
            let real = &mut rows[row][0];
            real.exponent = real.exponent.max(ea + ex);
        }
    }

    // Expand b - Ax in the supplied order. Multiply normalized mantissas
    // only, so products outside the binary64 range can still cancel.
    let parts = |v: f64| (v != 0.).then(|| binary_parts(v));
    for ([real, imag], b) in rows.iter_mut().zip(equations.rhs()) {
        imag.exponent = real.exponent;
        if let Some((m, e)) = parts(b.re) {
            real.add(m, e);
        }
        if let Some((m, e)) = parts(b.im) {
            imag.add(m, e);
        }
    }
    for (row, column, a) in terms {
        let [real, imag] = &mut rows[row];
        let x = solution[column];
        let (ar, ai) = (parts(a.re), parts(a.im));
        let (xr, xi) = (parts(x.re), parts(x.im));
        if let (Some((ma, ea)), Some((mx, ex))) = (ar, xr) {
            real.add(-ma * mx, ea + ex);
        }
        if let (Some((ma, ea)), Some((mx, ex))) = (ai, xi) {
            real.add(ma * mx, ea + ex);
        }
        if let (Some((ma, ea)), Some((mx, ex))) = (ar, xi) {
            imag.add(-ma * mx, ea + ex);
        }
        if let (Some((ma, ea)), Some((mx, ex))) = (ai, xr) {
            imag.add(-ma * mx, ea + ex);
        }
    }
    Ok(rows)
}

pub(super) fn ac_correction_rhs(
    equations: &impl AcSystem,
    solution: &DVector<Complex64>,
) -> Option<DVector<Complex64>> {
    let rows = ac_residual_rows(equations, solution, equations.correction_entries()).ok()?;
    let mut rhs = DVector::zeros(rows.len());
    for (value, [real, imag]) in rhs.iter_mut().zip(rows) {
        *value = Complex64::new(real.rounded()?, imag.rounded()?);
    }
    Some(rhs)
}

fn verify_ac(equations: &impl AcSystem, solution: &DVector<Complex64>) -> Result<()> {
    let rows = ac_residual_rows(equations, solution, equations.sparse_entries())?;
    if let Some(row) = rows.iter().position(|row| !ac_row_is_small(row)) {
        return Err(SpicError::Solver(format!(
            "AC solution residual is too large in equation {}",
            row + 1
        )));
    }
    Ok(())
}

/// Both components share one scale.
fn ac_row_residual([real, imag]: &[RowResidual; 2]) -> f64 {
    (real.sum + real.correction).abs() + (imag.sum + imag.correction).abs()
}

fn ac_row_is_small(row: &[RowResidual; 2]) -> bool {
    ac_row_residual(row) <= RELATIVE_TOLERANCE * (row[0].magnitude + row[1].magnitude)
}

/// Apply [`all_rounding`] to a real system. Every linearized device adds to
/// the RHS, so a row may have one. It must be as small as the noise. A bias
/// needs no digits below that, unlike an AC output that falls by decades.
pub(super) fn residual_is_rounding(
    equations: &EquationSystem,
    solution: &DVector<f64>,
    correction: &DVector<f64>,
) -> bool {
    let Ok(rows) = verification_rows(equations, solution) else {
        return false;
    };
    let failed = rows.iter().zip(&equations.rhs).map(|(row, drive)| {
        let residual = (row.sum + row.correction).abs() * 2f64.powi(row.exponent);
        (!row.is_small()).then(|| residual.max(drive.abs()))
    });
    all_rounding(
        equations.voltage_unknowns(),
        equations.sparse_entries(),
        solution,
        correction,
        Allowance {
            noise: 1.0,
            least: 1e-30,
            largest_current: 1e6,
        },
        failed,
    )
}

/// Apply [`all_rounding`] to an AC system. An equation with its own
/// excitation must still balance that.
pub(super) fn ac_residual_is_rounding(
    equations: &impl AcSystem,
    solution: &DVector<Complex64>,
    correction: &DVector<Complex64>,
) -> bool {
    let Ok(rows) = ac_residual_rows(equations, solution, equations.sparse_entries()) else {
        return false;
    };
    let failed = rows.iter().zip(equations.rhs()).map(|(row, &drive)| {
        let scale = 2f64.powi(row[0].exponent.max(row[1].exponent));
        let excess = if drive == Complex64::ZERO {
            ac_row_residual(row) * scale
        } else {
            f64::INFINITY
        };
        (!ac_row_is_small(row)).then_some(excess)
    });
    all_rounding(
        equations.voltage_unknowns(),
        equations.sparse_entries(),
        solution,
        correction,
        Allowance {
            noise: 1e-6,
            least: 0.0,
            largest_current: f64::INFINITY,
        },
        failed,
    )
}

struct Allowance {
    /// Error to allow in any unknown, in units of the rounding noise.
    noise: f64,
    /// Volts or amperes that never count. When every source falls to zero,
    /// so does the noise, but not what capacitors keep of earlier noise.
    least: f64,
    /// Refuse a solution with a branch current above this. An ideal diode at
    /// 1e12 A hides loads above about 100 ohm. Voltages have no limit, since
    /// `.TF` drives 1 A into the output impedance.
    largest_current: f64,
}

/// Decide whether every residual that fails the relative test is rounding
/// noise of the solve. A diode in deep reverse bias can leave a node with a
/// true current of 1e-200 A. The solve then returns a value near 1e-36 A,
/// which no relative test of that row alone can accept.
///
/// Elimination loses about n ε of the largest terms that a row can have, so
/// weigh its coefficients with the largest voltage or current of the whole
/// solution. The absolute limit keeps a wild solution from raising its own
/// allowance.
///
/// A tiny current can matter where a large gain senses it. The last
/// refinement step estimates the remaining error of each unknown, so it must
/// be small too, relative to the unknown or to the noise of the solve.
fn all_rounding<T: ComplexField<RealField = f64>>(
    nodes: usize,
    entries: impl Iterator<Item = (usize, usize, T)>,
    solution: &DVector<T>,
    correction: &DVector<T>,
    allowance: Allowance,
    // The amount to explain in each row that failed.
    failed: impl Iterator<Item = Option<f64>>,
) -> bool {
    // Amperes for a node equation, volts for a branch equation.
    const ABSOLUTE_LIMIT: f64 = 1e-12;
    const CORRECTION_LIMIT: f64 = 1e-6;
    let Allowance { noise, least, .. } = allowance;
    let size = |value: &T| value.clone().modulus();
    let largest = |values: &[T]| values.iter().map(size).fold(0.0, f64::max);
    let (voltages, currents) = solution.as_slice().split_at(nodes);
    let scales = [largest(voltages), largest(currents)];
    if scales[1] > allowance.largest_current {
        return false;
    }
    let rounding = solution.len() as f64 * f64::EPSILON;
    let mut unknowns = solution.iter().zip(correction).enumerate();
    if !unknowns.all(|(index, (value, change))| {
        let floor = rounding * scales[usize::from(index >= nodes)];
        let absolute = (noise * floor).clamp(least, ABSOLUTE_LIMIT);
        size(change) <= (CORRECTION_LIMIT * size(value)).max(absolute)
    }) {
        return false;
    }
    let mut terms = vec![0.0; solution.len()];
    for (row, column, a) in entries {
        terms[row] += size(&a) * scales[usize::from(column >= nodes)];
    }
    let mut rows = failed.zip(terms);
    rows.all(|(excess, terms)| {
        excess.is_none_or(|excess| excess <= (rounding * terms).clamp(least, ABSOLUTE_LIMIT))
    })
}

#[cfg(test)]
mod ac_parity;

#[cfg(test)]
mod real_parity;

#[cfg(test)]
mod tests {
    use super::super::matrix::{solve_ac_shortcut, solve_ac_verified};
    use super::*;
    use crate::{solver::SparseSolver, stamping::IntrinsicNodes};

    #[test]
    fn refinement_retains_a_tiny_residual_across_entry_permutations() {
        // If the two large pairs are interleaved, adding 1e-40 to the
        // 1e-20 already in the compensation term loses the entire residual.
        let x = DVector::from_vec(vec![1., -1., 1e-20, -1e-20, 1e-40]);
        let mut equations = EquationSystem::new(x.len());
        for column in 0..x.len() {
            equations.add_matrix(0, column, -1.);
        }
        for order in [[0, 1, 2, 3, 4], [0, 2, 4, 3, 1], [1, 3, 4, 2, 0]] {
            let terms = order.into_iter().map(|column| (0, column, -1.));
            let rows = residual_rows(&equations, &x, in_column_order(terms)).unwrap();
            assert_eq!(rows[0].unscaled(), Some(1e-40));
        }
        assert_eq!(correction_rhs(&equations, &x).unwrap()[0], 1e-40);
    }

    #[test]
    fn an_ac_residual_below_the_normal_range_still_allows_a_correction() {
        let mut equations = ComplexEquationSystem::new(2);
        for (row, value) in [(0, 3e-200), (1, 1.)] {
            equations.matrix_entries.insert((row, row), value.into());
        }
        let x = DVector::from_vec(vec![Complex64::new(1.1e-115, 0.), Complex64::new(1.1, 0.)]);
        let rhs = ac_correction_rhs(&equations, &x).unwrap();
        assert_eq!(rhs[0], Complex64::from(-3e-200 * 1.1e-115));
        assert_eq!(rhs[1], Complex64::from(-1.1));
    }

    #[test]
    fn a_real_residual_below_the_normal_range_still_allows_a_correction() {
        let mut equations = EquationSystem::new(2);
        for (row, value) in [(0, 3e-200), (1, 1.)] {
            equations.matrix_entries.insert((row, row), value);
        }
        let x = DVector::from_row_slice(&[1.1e-115, 1.1]);
        let rhs = correction_rhs(&equations, &x).unwrap();
        assert_eq!(rhs.as_slice(), [-3e-200 * 1.1e-115, -1.1]);
    }

    #[test]
    fn a_loop_of_voltage_sources_can_exceed_the_current_limit() {
        // V1 and V2 share node 0 and circulate a current. Node 1 holds the noise of an idle element.
        for (loop_current, expected) in [(0.9e6, true), (1.1e6, false)] {
            let mut equations = EquationSystem::new(4);
            equations.node_unknowns = 2;
            for (row, column, value) in [
                (0, 2, 1.),
                (0, 3, 1.),
                (1, 1, 1e-20),
                (2, 0, 1.),
                (3, 0, 1.),
            ] {
                equations.matrix_entries.insert((row, column), value);
            }
            equations.rhs[2] = 1.;
            equations.rhs[3] = 1.;
            let solution = DVector::from_row_slice(&[1., 1e-16, loop_current, -loop_current]);
            assert!(verify(&equations, &solution).is_err());
            let accepted = residual_is_rounding(&equations, &solution, &DVector::zeros(4));
            assert_eq!(accepted, expected, "{loop_current}");
        }
    }

    #[test]
    fn a_companion_current_of_an_idle_diode_counts_as_rounding() {
        // V1 drives node 1 and a 1 kOhm load. V2 holds the other end of an
        // idle diode at 0 V. The diode adds a tiny current to its nodes.
        let g = 1e-32;
        let system = |companion: f64| {
            let mut equations = EquationSystem::new(4);
            equations.node_unknowns = 2;
            for (row, column, value) in [
                (0, 0, 1e-3),
                (0, 1, -g),
                (0, 2, 1.),
                (1, 0, -g),
                (1, 1, g),
                (1, 3, 1.),
                (2, 0, 1.),
                (3, 1, 1.),
            ] {
                equations.matrix_entries.insert((row, column), value);
            }
            equations.rhs[1] = companion;
            equations.rhs[2] = 1.;
            equations
        };
        let settled = [0.; 4];
        let accepts = |companion: f64, values: [f64; 4], correction: [f64; 4]| {
            let equations = system(companion);
            let solution = DVector::from_row_slice(&values);
            assert!(verify(&equations, &solution).is_err());
            residual_is_rounding(&equations, &solution, &DVector::from_row_slice(&correction))
        };
        // 4 ε of the largest current, 1e-3 A, is 8.9e-19 A.
        let noisy = [1., 0., -1e-3, 1e-28];
        assert!(accepts(2e-33, noisy, settled));
        assert!(accepts(8e-19, noisy, settled));
        assert!(!accepts(1e-18, noisy, settled));
        assert!(!accepts(2e-33, [1., 0., -1e-3, 1e-18], settled));
        // A larger current of its own must balance to the usual 1e-8.
        assert!(accepts(8e-19, [1., 0., -1e-3, 7.9e-19], settled));
        assert!(!accepts(1e-18, [1., 0., -1e-3, 9.9e-19], settled));
        assert!(!accepts(2e-33, [1., 0., -1e-3, f64::NAN], settled));
        // Residuals and corrections below 1e-30 never count, but a small
        // residual does not excuse a large correction.
        let quiet = |residual: f64, change: f64| {
            let mut equations = system(residual);
            equations.rhs[2] = 1e-60;
            let solution = DVector::from_row_slice(&[1e-60, 0., -1e-63, 0.]);
            let correction = DVector::from_row_slice(&[0., change, 0., 0.]);
            residual_is_rounding(&equations, &solution, &correction)
        };
        assert!(quiet(0.9e-30, 0.) && !quiet(1.1e-30, 0.));
        assert!(quiet(1e-40, 0.9e-30) && !quiet(1e-40, 1.1e-30));
        // The error of a voltage may reach 4 ε of the largest voltage.
        assert!(accepts(2e-33, noisy, [0., 8e-16, 0., 0.]));
        assert!(!accepts(2e-33, noisy, [0., 9e-16, 0., 0.]));
        assert!(accepts(2e-33, noisy, [0.9e-6, 0., 0., 0.]));
        assert!(!accepts(2e-33, noisy, [1.1e-6, 0., 0., 0.]));
        // It never exceeds 1 pV, even beside 4 kV.
        let mut equations = system(2e-33);
        equations.rhs[2] = 4e3;
        let solution = DVector::from_row_slice(&[4e3, 0., -4., 1e-28]);
        for (change, expected) in [(0.9e-12, true), (1.1e-12, false)] {
            let correction = DVector::from_row_slice(&[0., change, 0., 0.]);
            let accepted = residual_is_rounding(&equations, &solution, &correction);
            assert_eq!(accepted, expected, "{change}");
        }
        // Rounding beside a megaampere can hide real errors.
        for (volts, amperes, expected) in [(1e9, 1., true), (1., 0.9e6, true), (1., 1.1e6, false)] {
            let mut equations = system(2e-33);
            equations.rhs[2] = volts;
            equations.matrix_entries.insert((0, 0), amperes / volts);
            let solution = DVector::from_row_slice(&[volts, 0., -amperes, 1e-28]);
            let accepted =
                residual_is_rounding(&equations, &solution, &DVector::from_row_slice(&settled));
            assert_eq!(accepted, expected, "{volts} V, {amperes} A");
        }
    }

    #[test]
    fn only_rounding_noise_passes_after_the_relative_ac_test() {
        // V1 drives node 1 and a 1 kOhm load. A clamp diode in deep reverse
        // bias connects it to node 2, which V2 holds at 0 V. The unknowns
        // are both voltages and both source currents.
        let g = 1e-212;
        let system = |drive: f64| {
            let mut equations = ComplexEquationSystem::new(4);
            equations.node_unknowns = 2;
            for (row, column, value) in [
                (0, 0, 1e-3),
                (0, 1, -g),
                (0, 2, 1.),
                (1, 0, -g),
                (1, 1, g),
                (1, 3, 1.),
                (2, 0, 1.),
                (3, 1, 1.),
            ] {
                equations.matrix_entries.insert((row, column), value.into());
            }
            equations.rhs[2] = drive.into();
            equations
        };
        let candidate = |values: [f64; 4]| DVector::from_iterator(4, values.map(Complex64::from));
        let settled = DVector::zeros(4);

        let equations = system(1.);
        let accepts = |values| ac_residual_is_rounding(&equations, &candidate(values), &settled);
        let relative = |values| verify_ac(&equations, &candidate(values)).is_ok();
        let exact = [1., 0., -1e-3, g];
        assert!(relative(exact) && accepts(exact));
        let noisy = [1., 0., -1e-3, 1e-28];
        assert!(!relative(noisy) && accepts(noisy));
        for wrong in [
            [1., 0., -1e-3, 1e-17],
            [1., 1e-14, -1e-3, 1e-28],
            [1. + 1e-6, 0., -1e-3, 1e-28],
            [1., 0., -1.001e-3, 1e-28],
            [1., 0., -1e-3, f64::NAN],
        ] {
            assert!(!accepts(wrong), "{wrong:?}");
        }

        // An AC output can fall by hundreds of decades, so nothing is too
        // small to count: 4 ε of 1e-23 A is less than 1e-32 A.
        let quiet = system(1e-20);
        let accepts_quiet =
            |i| ac_residual_is_rounding(&quiet, &candidate([1e-20, 0., -1e-23, i]), &settled);
        assert!(accepts_quiet(0.8e-38) && !accepts_quiet(1e-37) && !accepts_quiet(0.9e-30));

        // The last correction must be small beside each unknown. The noise
        // of 1e-28 A counts from 4 ε of the largest current, 1e-3 A.
        for (correction, expected) in [
            ([0.9e-6, 0., 0., 0.], true),
            ([1.1e-6, 0., 0., 0.], false),
            ([0., 0., 0.9e-9, 0.], true),
            ([0., 0., 1.1e-9, 0.], false),
            ([0., 0., 0., 0.8e-24], true),
            ([0., 0., 0., 1e-24], false),
            ([0., 0.8e-21, 0., 0.], true),
            ([0., 1e-21, 0., 0.], false),
            ([f64::NAN, 0., 0., 0.], false),
        ] {
            let correction = candidate(correction);
            let accepted = ac_residual_is_rounding(&equations, &candidate(noisy), &correction);
            assert_eq!(accepted, expected, "{correction}");
        }

        // The same noise must not hide a current source at the clamp.
        let mut equations = system(1.);
        equations.rhs[1] = 1e-20.into();
        assert!(!ac_residual_is_rounding(
            &equations,
            &candidate(noisy),
            &settled
        ));

        // A large solution cannot raise its own allowance above 1 pA.
        let equations = system(1e30);
        let accepts =
            |i| ac_residual_is_rounding(&equations, &candidate([1e30, 0., -1e27, i]), &settled);
        assert!(accepts(1e-13) && !accepts(1e-11));
    }

    #[test]
    fn a_private_voltage_does_not_count_as_a_current() {
        // V1 drives node 1. A private node divides 1 V between two 1 kOhm
        // resistors, so 0.5 mA is the largest current. V2 holds node 2 at
        // 0 V behind an idle diode. The unknowns are the public voltages,
        // the private voltage and both source currents.
        const ENTRIES: [(usize, usize, f64); 11] = [
            (0, 0, 1e-3),
            (0, 2, -1e-3),
            (2, 0, -1e-3),
            (2, 2, 2e-3),
            (0, 1, -1e-32),
            (1, 0, -1e-32),
            (1, 1, 1e-32),
            (0, 3, 1.),
            (1, 4, 1.),
            (3, 0, 1.),
            (4, 1, 1.),
        ];
        let mut private = IntrinsicNodes::new(3);
        private.add(0, [1, 0, 0], [true, false, false]);
        let mut real = EquationSystem::new(2);
        real.reserve_intrinsic_nodes(private.clone());
        let mut complex = ComplexEquationSystem::new(2);
        complex.reserve_intrinsic_nodes(private);
        for name in ["V1", "V2"] {
            assert_eq!(
                real.register_branch_current(name),
                complex.register_branch_current(name)
            );
        }
        for (row, column, value) in ENTRIES {
            real.add_matrix(row, column, value);
            complex.add_matrix(row, column, value.into());
        }
        real.add_rhs(3, 1.);
        complex.add_rhs(3, 1.0.into());
        // 5 ε of the largest current is 5.6e-19 A. Next to 0.5 V, taken for
        // 0.5 A, an error 1000 times larger would pass.
        for (idle, expected) in [(4e-19, true), (1e-18, false), (4e-16, false)] {
            let x = DVector::from_row_slice(&[1., 0., 0.5, -5e-4, idle]);
            assert!(verify(&real, &x).is_err());
            let settled = DVector::zeros(5);
            assert_eq!(
                residual_is_rounding(&real, &x, &settled),
                expected,
                "{idle}"
            );
            let x = x.map(Complex64::from);
            let settled = settled.map(Complex64::from);
            assert!(verify_ac(&complex, &x).is_err());
            assert_eq!(
                ac_residual_is_rounding(&complex, &x, &settled),
                expected,
                "{idle}"
            );
        }
    }

    #[test]
    fn a_starved_clamp_does_not_block_an_accurate_amplifier_solution() {
        // One frequency of an operational amplifier macromodel with a 1 V
        // input. Two clamp diodes carry less than 1e-211 A. The solution in
        // the file comes from rational elimination of the same matrix.
        const NODES: usize = 17;
        const INPUT: usize = 19;
        let mut equations = ComplexEquationSystem::new(28);
        equations.node_unknowns = NODES;
        equations.rhs[INPUT] = Complex64::ONE;
        let mut expected = DVector::zeros(28);
        for line in include_str!("real_residual/clamped_amplifier.txt").lines() {
            let fields: Vec<_> = line.split_whitespace().collect();
            let index = |i: usize| fields[i].parse::<usize>().unwrap();
            let part = |i: usize| fields[i].parse::<f64>().unwrap();
            if fields[0] == "A" {
                let value = Complex64::new(part(3), part(4));
                equations.matrix_entries.insert((index(1), index(2)), value);
            } else {
                expected[index(1)] = Complex64::new(part(2), part(3));
            }
        }

        let dense = equations.dense_matrix().lu();
        let dense = |rhs: &DVector<Complex64>| dense.solve(rhs).ok_or(SpicError::SingularMatrix);
        assert!(solve_ac_shortcut(&equations, dense).is_err());
        let mut workspace = SparseSolver::new(28);
        let sparse = workspace
            .factor_complex_entries(28, equations.sparse_entries())
            .unwrap();
        for solution in [
            solve_ac_verified(&equations, dense).unwrap(),
            solve_ac_verified(&equations, |rhs| Ok(sparse(rhs))).unwrap(),
        ] {
            for (i, (x, exact)) in solution.iter().zip(&expected).enumerate() {
                let error = (x - exact).norm();
                assert!(error <= 1e-14 + 1e-9 * exact.norm(), "{i}: {x} {exact}");
            }
            // The same test still sees a small error of the output voltage.
            for scale in [1. + 1e-6, 1. - 1e-6] {
                let mut wrong = solution.clone();
                wrong[7] *= scale;
                assert!(!ac_residual_is_rounding(
                    &equations,
                    &wrong,
                    &DVector::zeros(28)
                ));
            }
        }
    }

    #[test]
    fn physical_balance_uses_the_scale_of_each_finite_row() {
        let tiny = f64::from_bits(1);
        let big = f64::MAX;
        assert!(balanced_terms(&[0.0, -0.0]));
        assert!(balanced_terms(&[tiny, -tiny]));
        assert!(!balanced_terms(&[tiny, tiny, -tiny]));
        assert!(balanced_terms(&[big, big, -big, -big]));
        assert!(!balanced_terms(&[big, big, -big]));
        assert!(!balanced_terms(&[f64::INFINITY, f64::NEG_INFINITY]));
        assert!(!balanced_terms(&[f64::NAN]));
    }

    #[test]
    fn a_tiny_imposed_voltage_can_be_recovered_without_relaxing_other_rows() {
        let mut equations = EquationSystem::new(2);
        equations.add_matrix(0, 0, 1e3);
        equations.add_matrix(0, 1, 1.0);
        equations.add_rhs(0, 1.0);
        equations.add_matrix(1, 0, -1.0);
        equations.add_rhs(1, -2e-16);
        let mut candidate = DVector::from_vec(vec![2.001e-16, 1.0 - 2e-13]);
        assert!(verify(&equations, &candidate).is_err());
        verify_candidate(&equations, &mut candidate).unwrap();
        assert_eq!(candidate[0], 2e-16);
        candidate[0] = 0.0;
        candidate[1] = 1.001;
        assert!(verify_candidate(&equations, &mut candidate).is_err());
    }

    #[test]
    fn zero_constraints_propagate_and_stop_at_a_nonzero_rhs() {
        let mut equations = EquationSystem::new(5);
        equations.add_matrix(0, 0, 1e-300);
        equations.add_matrix(1, 0, 1e-12);
        equations.add_matrix(1, 1, 1.0);
        equations.add_matrix(2, 0, 1.0);
        equations.add_matrix(2, 1, -1.0);
        equations.add_matrix(2, 2, 1.0);
        equations.add_matrix(3, 2, -1.0);
        equations.add_matrix(3, 3, 1.0);
        equations.add_rhs(3, 1e-310);
        equations.add_matrix(4, 3, -1.0);
        equations.add_matrix(4, 4, 1.0);

        let mut x = DVector::from_vec(vec![0.0, -1e-29, 1e-29, 1e-310, 1e-310]);
        verify_candidate(&equations, &mut x).unwrap();
        assert_eq!(x.as_slice(), &[0.0, 0.0, 0.0, 1e-310, 1e-310]);

        // A correction cannot excuse a residual in another row, even when
        // both the expected value and the discrepancy are subnormal.
        x[1] = 1e-29;
        x[4] = 0.0;
        assert!(verify_candidate(&equations, &mut x).is_err());
        x[1] = f64::NAN;
        x[4] = 1e-310;
        assert!(verify_candidate(&equations, &mut x).is_err());
    }

    #[test]
    fn complex_residual_checks_both_components_even_when_products_overflow() {
        let mut equations = ComplexEquationSystem::new(2);
        let a = Complex64::new(1e308, 1e308);
        equations.add_matrix(0, 0, a);
        equations.add_matrix(0, 1, -a);
        equations.add_rhs(0, a);
        let mut x = DVector::from_vec(vec![Complex64::new(3.0, 4.0), Complex64::new(2.0, 4.0)]);
        verify_ac(&equations, &x).unwrap();
        x[1].im = 3.0;
        assert!(verify_ac(&equations, &x).is_err());
    }

    #[test]
    fn binary_parts_preserve_normal_and_subnormal_significands() {
        assert_eq!(binary_parts(-12.0), (-1.5, 3));
        assert_eq!(binary_parts(f64::MIN_POSITIVE), (1.0, -1022));
        assert_eq!(binary_parts(f64::from_bits(1)), (1.0, -1074));
        assert_eq!(binary_parts(-f64::from_bits(3)), (-1.5, -1073));
        assert_eq!(binary_parts(f64::MAX), (2.0 - f64::EPSILON, 1023));
    }

    #[test]
    fn checks_cancellation_between_products_that_would_overflow() {
        let mut equations = EquationSystem::new(3);
        equations.add_matrix(0, 0, 1e308);
        equations.add_matrix(0, 1, 1e308);
        equations.add_matrix(0, 2, -1e308);
        equations.add_rhs(0, 1e308);

        verify(&equations, &DVector::from_vec(vec![2.0, 1.0, 2.0])).unwrap();
        let error = verify(&equations, &DVector::from_vec(vec![2.0, 2.0, 2.0]))
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("residual is too large in equation 1"),
            "{error}"
        );
    }

    #[test]
    fn checks_subnormal_right_hand_sides_and_products_below_the_f64_range() {
        let mut equations = EquationSystem::new(2);
        let tiny = f64::from_bits(1);
        equations.add_matrix(0, 0, f64::MIN_POSITIVE);
        equations.add_rhs(0, tiny);
        equations.add_matrix(1, 0, tiny);
        equations.add_matrix(1, 1, -tiny);

        verify(&equations, &DVector::from_element(2, f64::EPSILON)).unwrap();
        let error = verify(&equations, &DVector::from_vec(vec![f64::EPSILON, 0.0]))
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("residual is too large in equation 2"),
            "{error}"
        );
    }

    #[test]
    fn uses_each_rows_scale_to_detect_a_mismatch_in_a_tiny_row() {
        let mut equations = EquationSystem::new(2);
        equations.add_matrix(0, 0, 1e308);
        equations.add_rhs(0, 1e308);
        equations.add_matrix(1, 1, 1e-300);
        equations.add_rhs(1, 1e-310);

        verify(&equations, &DVector::from_vec(vec![1.0, 1e-10])).unwrap();
        let error = verify(&equations, &DVector::from_vec(vec![1.0, 0.0]))
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("residual is too large in equation 2"),
            "{error}"
        );
    }

    #[test]
    fn malformed_systems_and_nonfinite_values_return_errors() {
        let mut equations = EquationSystem::new(1);
        assert!(verify(&equations, &DVector::zeros(0)).is_err());
        assert!(verify(&equations, &DVector::from_element(1, f64::INFINITY)).is_err());
        equations.matrix_entries.insert((usize::MAX, 0), 1.0);
        assert!(verify(&equations, &DVector::zeros(1)).is_err());
        equations.matrix_entries.clear();
        equations.add_matrix(0, 0, f64::NAN);
        assert!(verify(&equations, &DVector::zeros(1)).is_err());
        equations.matrix_entries.clear();
        equations.rhs[0] = f64::INFINITY;
        assert!(verify(&equations, &DVector::zeros(1)).is_err());
        equations.rhs = DVector::zeros(0);
        assert!(verify(&equations, &DVector::zeros(1)).is_err());
    }
}
