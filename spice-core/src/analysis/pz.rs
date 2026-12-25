mod directive;
pub use directive::{PoleZeroInput, PoleZeroRoots, PoleZeroSweep};

use crate::circuit::elements::{CurrentSource, NonlinearMagneticCore, VoltageSource};
use crate::circuit::{Circuit, ElementType};
use crate::solver::MNAMatrixComplex;
use crate::{Result, SpicError};
use nalgebra::{linalg::Schur, DMatrix, DVector};
use num_complex::Complex64 as C;

pub struct PoleZeroAnalysis {
    pub input_node: String,
    pub output_node: String,
    pub input_source: String,
}

#[derive(Debug, Clone)]
pub struct PZResult {
    pub pole_real: Vec<f64>,
    pub pole_imag: Vec<f64>,
    pub zero_real: Vec<f64>,
    pub zero_imag: Vec<f64>,
}

impl PoleZeroAnalysis {
    pub fn new() -> Self {
        Self {
            input_node: String::from("in"),
            output_node: String::from("out"),
            input_source: String::from("V1"),
        }
    }

    pub fn input_node(mut self, node: &str) -> Self {
        self.input_node = node.to_string();
        self
    }

    pub fn output_node(mut self, node: &str) -> Self {
        self.output_node = node.to_string();
        self
    }

    pub fn input_source(mut self, source: &str) -> Self {
        self.input_source = source.to_string();
        self
    }

    /// Find finite poles and zeros of the small-signal transfer from an
    /// independent source to a node voltage. Each complex root is in rad/s.
    /// The input node must be a non-ground terminal of the named source.
    pub fn run(&self, circuit: &Circuit) -> Result<PZResult> {
        let node = |name: &str| {
            let index = circuit
                .get_node_index(name)
                .ok_or_else(|| SpicError::NodeNotFound(name.to_string()))?;
            index.checked_sub(1).ok_or_else(|| {
                SpicError::Analysis("pole-zero input and output must be non-ground nodes".into())
            })
        };
        let input = node(&self.input_node)?;
        let output = node(&self.output_node)?;
        let mut matches = circuit
            .elements()
            .iter()
            .filter(|device| device.get_name().eq_ignore_ascii_case(&self.input_source));
        let source = matches.next().ok_or_else(|| {
            SpicError::Analysis(format!(
                "pole-zero input source '{}' not found",
                self.input_source
            ))
        })?;
        if matches.next().is_some() || !source.get_nodes().contains(&(input + 1)) {
            return Err(SpicError::Analysis(format!(
                "pole-zero analysis requires a unique source '{}' connected to '{}'",
                self.input_source, self.input_node
            )));
        }

        let drive = if source.as_any().is::<VoltageSource>() {
            Drive::Source(source.get_name())
        } else if let Some(current) = source.as_any().downcast_ref::<CurrentSource>() {
            Drive::Current(current.node_n, current.node_p)
        } else {
            return Err(SpicError::Analysis(format!(
                "pole-zero input '{}' must be an independent source",
                self.input_source
            )));
        };
        transfer(circuit, drive, output, None)
    }
}

impl PoleZeroSweep {
    /// Solve the small-signal transfer between two ordered ports. Retain
    /// the DC bias and suppress other AC stimuli. An input voltage source
    /// already across the port supplies the drive, otherwise the small-signal
    /// matrix receives an extra ideal voltage constraint.
    pub fn run(&self, circuit: &Circuit) -> Result<PZResult> {
        let port = |positive: &str, negative: &str| {
            let resolve = |name: &str| {
                circuit
                    .get_node_index(name)
                    .ok_or_else(|| SpicError::NodeNotFound(name.into()))
            };
            let pair = (resolve(positive)?, resolve(negative)?);
            if pair.0 == pair.1 {
                return Err(SpicError::Analysis(
                    ".PZ ports require distinct terminals".into(),
                ));
            }
            Ok(pair)
        };
        let (p, n) = port(&self.input_positive, &self.input_negative)?;
        let (op, om) = port(&self.output_positive, &self.output_negative)?;
        let mut sources = circuit
            .elements()
            .iter()
            .filter_map(|element| element.as_any().downcast_ref::<VoltageSource>())
            .filter(|source| {
                let pair = (source.node_p, source.node_n);
                pair == (p, n) || pair == (n, p)
            });
        let drive = match (self.input, sources.next(), sources.next()) {
            (PoleZeroInput::Voltage, Some(source), None) => Drive::Source(&source.name),
            (PoleZeroInput::Voltage, None, _) => Drive::Voltage(p, n),
            (PoleZeroInput::Current, None, _) => Drive::Current(p, n),
            _ => {
                return Err(SpicError::Analysis(
                    ".PZ input port is shorted by an ideal voltage source".into(),
                ))
            }
        };
        // Reversing either port only flips the constant gain, leaving the roots unchanged.
        let (output, reference) = if op == 0 {
            (om - 1, None)
        } else {
            (op - 1, om.checked_sub(1))
        };
        let mut result = transfer(circuit, drive, output, reference)?;
        // Compute and check the complete transfer before selecting either subset.
        match self.roots {
            PoleZeroRoots::Poles => {
                result.zero_real.clear();
                result.zero_imag.clear();
            }
            PoleZeroRoots::Zeros => {
                result.pole_real.clear();
                result.pole_imag.clear();
            }
            PoleZeroRoots::Both => {}
        }
        Ok(result)
    }
}

#[derive(Clone, Copy)]
enum Drive<'a> {
    Source(&'a str),
    Voltage(usize, usize),
    Current(usize, usize),
}

fn transfer(
    circuit: &Circuit,
    excitation: Drive<'_>,
    output: usize,
    reference: Option<usize>,
) -> Result<PZResult> {
    for element in circuit.elements() {
        if element
            .get_nodes()
            .iter()
            .any(|&pin| pin >= circuit.node_count())
        {
            return Err(SpicError::InvalidElement(format!(
                "out-of-range terminal on '{}'",
                element.get_name()
            )));
        }
        if matches!(
            element.element_type(),
            ElementType::LosslessTransmissionLine
                | ElementType::LossyTransmissionLine
                | ElementType::BSIM3
                | ElementType::VDMOS
        ) || element.as_any().is::<NonlinearMagneticCore>()
        {
            return Err(SpicError::Analysis(format!(
                "pole-zero analysis does not support '{}'",
                element.get_name()
            )));
        }
    }
    // For the supported lumped models the AC stamp is exactly G + jωE.
    // Use the biased AC path so branch ordering, mutual inductance and the
    // semiconductor Jacobian agree with frequency-response calculations.
    let bias = super::ac::ac_bias(circuit)?;
    let stamp = |omega| {
        let mut matrix = match &bias {
            Some(state) => MNAMatrixComplex::stamp_ac_operating_point(circuit, omega, state),
            None => MNAMatrixComplex::stamp_ac(circuit, omega),
        };
        if let Drive::Voltage(p, n) = excitation {
            let branch = matrix.eq.allocate_branch();
            for (terminal, sign) in [(p, 1.0), (n, -1.0)] {
                if let Some(index) = terminal.checked_sub(1) {
                    matrix.eq.add_matrix(index, branch, C::new(sign, 0.0));
                    matrix.eq.add_matrix(branch, index, C::new(sign, 0.0));
                }
            }
        }
        matrix
    };
    let eq = stamp(1.0).into_checked_equations()?;
    let n = eq.num_nodes;
    if n > 512 {
        return Err(SpicError::Analysis(
            "dense pole-zero analysis supports at most 512 unknowns".into(),
        ));
    }
    let mut drive = DVector::zeros(n);
    match excitation {
        Drive::Source(name) => {
            let branch = eq
                .branch_current_index(name)
                .ok_or_else(|| SpicError::Analysis("missing voltage source branch".into()))?;
            drive[branch] = 1.0;
        }
        Drive::Voltage(..) => drive[n - 1] = 1.0,
        Drive::Current(positive, negative) => {
            if positive != 0 {
                drive[positive - 1] += 1.0;
            }
            if negative != 0 {
                drive[negative - 1] -= 1.0;
            }
        }
    }
    let mut g = DMatrix::zeros(n, n);
    let mut e = DMatrix::zeros(n, n);
    for (&(row, col), &value) in &eq.matrix_entries {
        g[(row, col)] = value.re;
        e[(row, col)] = value.im;
    }
    let unit_drive = drive.map(|v| C::new(v, 0.0));
    let response = |omega| {
        let mut matrix = stamp(omega);
        matrix.eq.rhs.copy_from(&unit_drive);
        let x = matrix.solve_ac()?;
        Ok(x[output] - reference.map_or(C::default(), |i| x[i]))
    };
    // A grounded ideal source fixes one voltage. Pair the voltage
    // equation with that unknown, and KCL with its branch current.
    // The measured voltage then depends only on the source voltage,
    // unless a current-controlled element also needs the source KCL.
    for device in circuit.elements() {
        if let Some(v) = device.as_any().downcast_ref::<VoltageSource>() {
            if (v.node_p == 0) != (v.node_n == 0) {
                let row = v.node_p.max(v.node_n) - 1;
                let branch = eq
                    .branch_current_index(&v.name)
                    .ok_or(SpicError::SingularMatrix)?;
                g.swap_rows(row, branch);
                e.swap_rows(row, branch);
                drive.swap_rows(row, branch);
            }
        }
    }
    if let Drive::Voltage(p, m) = excitation {
        if p == 0 || m == 0 {
            let row = p.max(m) - 1;
            g.swap_rows(row, n - 1);
            e.swap_rows(row, n - 1);
            drive.swap_rows(row, n - 1);
        }
    }
    if let Some(reference) = reference {
        // Substitute V(out) = V(diff) + V(ref) in both pencils.
        // Cramer's rule can now use the differential voltage as a
        // single unknown. The verification solve uses the original nodes.
        for i in 0..n {
            g[(i, reference)] += g[(i, output)];
            e[(i, reference)] += e[(i, output)];
        }
    }
    // Remove unrelated blocks structurally. Computing the same hidden
    // mode twice can leave a spurious pair after numerical cancellation.
    let indices = connected_indices(&g, &e, output);
    let output = indices.iter().position(|&i| i == output).unwrap();
    let mut drive = drive.select_rows(&indices);
    if drive.amax() == 0.0 {
        return Err(SpicError::Analysis(
            "pole-zero drive is disconnected from the output".into(),
        ));
    }
    let mut g = g.select_rows(&indices).select_columns(&indices);
    let mut e = e.select_rows(&indices).select_columns(&indices);
    let rates: Vec<_> = (0..indices.len())
        .filter_map(|i| {
            let storage = e.row(i).amax();
            (storage > 0.0).then(|| g.row(i).amax() / storage)
        })
        .collect();
    // Balance storage variables before testing numerical rank. An
    // inductor in henries and capacitor in farads can differ by many
    // orders of magnitude even when both determine the same resonance.
    for i in 0..indices.len() {
        let scale = e.row(i).amax().sqrt();
        if scale > 0.0 {
            e.row_mut(i).unscale_mut(scale);
            g.row_mut(i).unscale_mut(scale);
            drive[i] /= scale;
        }
    }
    for i in 0..indices.len() {
        let scale = e.column(i).amax();
        if scale > 0.0 {
            e.column_mut(i).unscale_mut(scale);
            g.column_mut(i).unscale_mut(scale);
        }
    }
    // Cramer's rule gives H(s) = det(N(s)) / det(G + sE), where N
    // replaces exactly the requested output column by the unit drive.
    let denominator = (g.clone(), e.clone());
    g.set_column(output, &drive);
    e.column_mut(output).fill(0.0);
    let verified_roots = |prepare: fn(&mut DMatrix<f64>, &DMatrix<f64>)| {
        let roots = |(mut g, e): (DMatrix<f64>, DMatrix<f64>), label| {
            prepare(&mut g, &e);
            finite_roots(g, e, label)
        };
        let mut poles = roots(denominator.clone(), "denominator")?;
        let mut zeros = roots((g.clone(), e.clone()), "numerator")?;
        cancel_common_roots(&mut poles, &mut zeros);
        verify_transfer(&poles, &zeros, rates.clone(), response)?;
        Ok((poles, zeros))
    };
    // Neither scaling is accurate for every circuit, but the AC response
    // tells which roots to trust. Report the first error if both fail.
    let (poles, zeros) = verified_roots(|_, _| ())
        .or_else(|error: SpicError| verified_roots(scale_static_columns).map_err(|_| error))?;
    Ok(PZResult {
        pole_real: poles.iter().map(|p| p.re).collect(),
        pole_imag: poles.iter().map(|p| p.im).collect(),
        zero_real: zeros.iter().map(|p| p.re).collect(),
        zero_imag: zeros.iter().map(|p| p.im).collect(),
    })
}

/// Cross-check the roots against newly stamped AC responses. The gain factor
/// is unknown but must be constant. Work in log space so that products of
/// dimensional root differences cannot overflow or underflow.
fn verify_transfer(
    poles: &[C],
    zeros: &[C],
    mut rates: Vec<f64>,
    response: impl Fn(f64) -> Result<C>,
) -> Result<()> {
    rates.extend(poles.iter().chain(zeros).map(|r| r.norm()));
    rates.retain(|r| r.is_finite() && *r > 0.0);
    if rates.is_empty() {
        rates.push(1.0);
    }
    rates.sort_by(f64::total_cmp);
    // Probe below, inside and above the band. Include rates from the
    // original stamps so a missed storage mode can also be detected.
    let mut reference: Option<C> = None;
    let mut checked = 0;
    for omega in [
        rates[0] * 0.37,
        rates[rates.len() / 2] * 0.83,
        rates[rates.len() - 1] * 1.91,
    ] {
        if !omega.is_finite() || omega <= 0.0 {
            continue;
        }
        let s = C::new(0.0, omega);
        // At a pole or zero on the imaginary axis the gain ratio is undefined.
        if poles
            .iter()
            .chain(zeros)
            .any(|r| (s - r).norm() < 1e-8 * omega)
        {
            continue;
        }
        let gain = response(omega)?;
        let log_product = |roots: &[C]| roots.iter().map(|r| (s - r).ln()).sum::<C>();
        let log_scale = gain.ln() + log_product(poles) - log_product(zeros);
        let baseline = *reference.get_or_insert(log_scale);
        let error = ((log_scale - baseline).exp() - 1.0).norm();
        if !error.is_finite() || error > 1e-5 {
            return Err(SpicError::Solver(format!(
                "pole-zero roots disagree with AC response at {omega:e} rad/s"
            )));
        }
        checked += 1;
    }
    if checked < 2 {
        return Err(SpicError::Solver(
            "could not verify pole-zero frequency response".into(),
        ));
    }
    Ok(())
}

fn connected_indices(g: &DMatrix<f64>, e: &DMatrix<f64>, output: usize) -> Vec<usize> {
    let mut connected = vec![false; g.nrows()];
    let mut work = vec![output];
    connected[output] = true;
    while let Some(i) = work.pop() {
        for j in 0..connected.len() {
            if !connected[j] && (g[(i, j)] != 0.0 || e[(i, j)] != 0.0) {
                connected[j] = true;
                work.push(j);
            }
        }
    }
    (0..connected.len()).filter(|&i| connected[i]).collect()
}

/// A column without storage has no scale of its own. Next to the stiff
/// conductances of a junction the orthogonal transformations can lose its
/// coupling. The finite roots do not depend on the scale of a column, and
/// powers of two change no digits.
fn scale_static_columns(g: &mut DMatrix<f64>, e: &DMatrix<f64>) {
    let largest = g.amax();
    for (mut column, storage) in g.column_iter_mut().zip(e.column_iter()) {
        let ratio = largest / column.amax();
        if storage.amax() == 0.0 && ratio.is_normal() {
            column.scale_mut(ratio.log2().floor().exp2());
        }
    }
}

/// Deflate the algebraic constraints in the matrix pencil before taking
/// eigenvalues. The energy-storage matrix E is usually singular in MNA.
fn finite_roots(mut g: DMatrix<f64>, mut e: DMatrix<f64>, label: &str) -> Result<Vec<C>> {
    let singular = || {
        SpicError::Analysis(format!(
            "pole-zero {label} is singular or numerically rank deficient"
        ))
    };
    // Each null direction of G gives at least one root exactly at
    // s = 0. Preserve these roots across the orthogonal transformations,
    // where a true DC zero can acquire a tiny positive real part.
    let origin = g
        .clone()
        .full_piv_lu()
        .u()
        .diagonal()
        .iter()
        .filter(|&&d| d == 0.0)
        .count();
    let tolerance = 32.0 * f64::EPSILON * g.nrows() as f64;
    let e_tol = tolerance * e.amax();
    if !g.iter().chain(e.iter()).all(|v| v.is_finite()) {
        return Err(singular());
    }
    // Eliminate explicit algebraic unknowns first when their block is
    // invertible. This avoids rotating a tiny conductance into a unit
    // branch coefficient and then losing it to cancellation.
    let (static_rows, dynamic_rows): (Vec<_>, Vec<_>) =
        (0..e.nrows()).partition(|&i| e.row(i).amax() == 0.0);
    let (static_cols, dynamic_cols): (Vec<_>, Vec<_>) =
        (0..e.ncols()).partition(|&i| e.column(i).amax() == 0.0);
    if !static_rows.is_empty() && !dynamic_rows.is_empty() && static_rows.len() == static_cols.len()
    {
        let fixed = g.select_rows(&static_rows);
        let block = fixed.select_columns(&static_cols);
        if let Some(x) = block
            .full_piv_lu()
            .solve(&fixed.select_columns(&dynamic_cols))
        {
            let dynamic = g.select_rows(&dynamic_rows);
            g = dynamic.select_columns(&dynamic_cols) - dynamic.select_columns(&static_cols) * x;
            e = e.select_rows(&dynamic_rows).select_columns(&dynamic_cols);
        }
    }
    loop {
        let n = g.nrows();
        let qr = e.clone().col_piv_qr();
        let rank = qr
            .r()
            .diagonal()
            .iter()
            .take_while(|&&v| v.abs() > e_tol)
            .count();
        if rank == n {
            // E is now nonsingular. Bounded real Schur iteration keeps
            // conjugate pairs and signs, including right-half-plane roots.
            let a = e.full_piv_lu().solve(&(-g)).ok_or_else(singular)?;
            if !a.iter().all(|x| x.is_finite()) {
                return Err(singular());
            }
            let mut roots = if n == 2 {
                quadratic_roots(&a)
            } else {
                let schur = Schur::try_new(a, f64::EPSILON, 128 * n).ok_or_else(|| {
                    SpicError::Solver(format!("pole-zero {label} Schur iteration failed"))
                })?;
                schur.complex_eigenvalues().iter().copied().collect()
            };
            if !roots.iter().all(|root| root.is_finite()) {
                return Err(singular());
            }
            if roots.len() < origin {
                return Err(singular());
            }
            roots.sort_by(|a, b| a.norm().total_cmp(&b.norm()));
            roots[..origin].fill(C::default());
            roots.sort_by(|a, b| a.re.total_cmp(&b.re).then(a.im.total_cmp(&b.im)));
            return Ok(roots);
        }

        // Qᵀ E has n-r zero rows. The same rows of Qᵀ G impose
        // constraints R x = 0. Restrict the remaining equations to the
        // orthogonal complement of the columns of Rᵀ and repeat.
        qr.q_tr_mul(&mut g);
        qr.q_tr_mul(&mut e);
        let mut constraints = g.rows(rank, n - rank).transpose();
        for mut row in constraints.column_iter_mut() {
            let scale = row.amax();
            if scale == 0.0 || !scale.is_finite() {
                return Err(singular());
            }
            row.unscale_mut(scale);
        }
        let constraints = constraints.col_piv_qr();
        if constraints
            .r()
            .diagonal()
            .iter()
            .any(|v| v.abs() <= tolerance)
        {
            return Err(singular());
        }
        if rank == 0 {
            return if origin == 0 {
                Ok(Vec::new())
            } else {
                Err(singular())
            };
        }
        let project = |matrix: DMatrix<f64>| {
            let mut rows = matrix.rows(0, rank).transpose();
            constraints.q_tr_mul(&mut rows);
            rows.rows(n - rank, rank).transpose()
        };
        g = project(g);
        e = project(e);
    }
}

// Recover a widely separated slow mode from the product of the roots.
// Directly subtracting nearly equal half-trace and square root loses it.
fn quadratic_roots(a: &DMatrix<f64>) -> Vec<C> {
    let scale = a.amax();
    if scale == 0.0 {
        return vec![C::default(); 2];
    }
    let m = a / scale;
    let half_trace = (m[(0, 0)] + m[(1, 1)]) / 2.0;
    let half_diff = (m[(0, 0)] - m[(1, 1)]) / 2.0;
    let bc = m[(0, 1)] * m[(1, 0)];
    let disc = half_diff.mul_add(half_diff, bc);
    if disc < 0.0 {
        let root = C::new(half_trace, (-disc).sqrt()) * scale;
        return vec![root, root.conj()];
    }
    let large = half_trace + disc.sqrt().copysign(half_trace);
    if large == 0.0 {
        return vec![C::default(); 2];
    }
    let det = m[(0, 0)].mul_add(m[(1, 1)], -bc) - m[(0, 1)].mul_add(m[(1, 0)], -bc);
    vec![C::from(large * scale), C::from(det / large * scale)]
}

// Unobservable or undriven modes occur in both determinants. Cancel at
// most one zero per pole, retaining the multiplicity of the remaining roots.
fn cancel_common_roots(poles: &mut Vec<C>, zeros: &mut Vec<C>) {
    poles.retain(|&p| {
        let Some((index, distance)) = zeros
            .iter()
            .enumerate()
            .map(|(i, z)| (i, (p - z).norm()))
            .min_by(|a, b| a.1.total_cmp(&b.1))
        else {
            return true;
        };
        // At a high-Q notch the imaginary parts nearly coincide, yet a
        // small difference in damping gives a measurable response.
        if distance <= 1e-9 * p.re.abs().min(zeros[index].re.abs()) {
            zeros.remove(index);
            false
        } else {
            true
        }
    });
}

impl Default for PoleZeroAnalysis {
    fn default() -> Self {
        Self::new()
    }
}

pub fn classify_poles(poles: &[C]) -> (Vec<C>, Vec<C>) {
    let mut stable = Vec::new();
    let mut unstable = Vec::new();

    for pole in poles {
        if pole.re < 0.0 {
            stable.push(*pole);
        } else {
            unstable.push(*pole);
        }
    }

    (stable, unstable)
}

/// Magnitude at s = 0 for a transfer with monic numerator and denominator.
/// Roots alone do not determine the circuit gain. For the signed gain of a
/// circuit use [`super::TransferFunctionAnalysis`] at its operating point.
/// A remaining pole at the origin gives infinity and a zero gives zero.
pub fn dc_gain(poles: &[C], zeros: &[C]) -> f64 {
    let log_product = |roots: &[C]| {
        roots
            .iter()
            .filter(|&&r| r != C::ZERO)
            .map(|r| r.norm().ln())
            .sum::<f64>()
    };
    let at_origin = |roots: &[C]| roots.iter().filter(|&&r| r == C::ZERO).count();
    match at_origin(poles).cmp(&at_origin(zeros)) {
        std::cmp::Ordering::Greater => f64::INFINITY,
        std::cmp::Ordering::Less => 0.0,
        std::cmp::Ordering::Equal => (log_product(zeros) - log_product(poles)).exp(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_static_columns_with_entries_are_scaled() {
        // Column 0 has storage. Columns 1 and 2 are static, and 2 is empty.
        // Column 3 is so small that no finite factor lifts it to the first.
        let mut g = DMatrix::from_row_slice(2, 4, &[3., 5e-7, 0., 1e-310, -7., 3e-7, 0., 0.]);
        let e = DMatrix::from_row_slice(2, 4, &[1., 0., 0., 0., 0., 0., 0., 0.]);
        scale_static_columns(&mut g, &e);
        // 7 / 5e-7 is between 2^23 and 2^24.
        let factor = 23f64.exp2();
        let expected = [3., 5e-7 * factor, 0., 1e-310, -7., 3e-7 * factor, 0., 0.];
        assert_eq!(g, DMatrix::from_row_slice(2, 4, &expected));
    }
}
