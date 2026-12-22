//! One immutable sparse AC layout per sweep of native RLC networks,
//! linear controlled sources and supported fixed-bias semiconductors.

#[cfg(test)]
mod block_profile;
#[cfg(test)]
mod controlled;
#[cfg(test)]
mod diodes;
#[cfg(test)]
mod fets;
#[cfg(test)]
mod partition;
#[cfg(test)]
mod profile;
#[cfg(feature = "experimental-ac-scalar")]
mod scalar;

use super::{matrix::solve_ac_verified, real_residual::AcSystem, MNAMatrixComplex, SolverConfig};
use crate::{
    circuit::{
        elements::{
            Capacitor, CurrentSource, Diode, Inductor, Mosfet, MutualInductor, Resistor,
            VoltageSource, CCCS, CCVS, JFET, VCCS, VCVS,
        },
        Circuit, ElementState,
    },
    solver::{sparse_solver::CachedSymbolic, SparseSolver},
    stamping::ComplexEquationSystem,
    Result, SpicError,
};
use nalgebra::DVector;
use num_complex::Complex64;
use std::any::TypeId;

pub(crate) struct AcPlan {
    pub(crate) equations: ComplexEquationSystem,
    columns: CachedSymbolic,
    #[cfg(feature = "experimental-ac-scalar")]
    scalar: Option<scalar::ScalarPlan>,
    base: Vec<Complex64>,
    // Slot and signed coefficient of jω in the stamped matrix.
    reactive_slots: Vec<(usize, f64)>,
}

impl AcPlan {
    #[cfg(test)]
    pub(crate) fn compile(circuit: &Circuit) -> Option<Self> {
        Self::compile_with_bias(circuit, None)
    }

    pub(crate) fn compile_with_bias(
        circuit: &Circuit,
        bias: Option<&ElementState>,
    ) -> Option<Self> {
        enum Reactive<'a> {
            Cap(usize, usize, f64),
            Coil(&'a Inductor),
            Pair(&'a MutualInductor),
            Junction(usize),
        }
        // Keep every physical branch separate. Even within one transistor
        // several branches can reach the same slot when terminals are tied.
        fn add_storage(
            reactive: &mut Vec<Reactive<'_>>,
            branches: impl Iterator<Item = (usize, usize, f64)>,
        ) -> Option<()> {
            for (p, n, c) in branches {
                if !c.is_finite() || c < 0. {
                    return None;
                }
                if c != 0. {
                    reactive.push(Reactive::Cap(p, n, c));
                }
            }
            Some(())
        }

        // Check concrete types before doing any stamping. A custom element
        // can identify itself as a resistor and still depend on frequency.
        let mut nodes = circuit.node_count().saturating_sub(1);
        // Eligible devices add at most one branch or private anode each.
        // Skip the model evaluations when even that bound is dense.
        let config = SolverConfig::default();
        if !config.should_use_sparse(nodes.saturating_add(circuit.elements().len())) {
            return None;
        }
        let mut reactive = Vec::new();
        let mut coupled = false;
        for (id, element) in circuit.elements().iter().enumerate() {
            let kind = element.as_ref().type_id();
            // Linear E/F/G/H stamps are frequency independent. Leave the
            // unnamed resistive sense models on the ordinary path. The
            // checked zero-frequency stamp resolves all named controls
            // against the complete branch registry, including forward refs.
            if kind == TypeId::of::<VoltageSource>() || kind == TypeId::of::<VCVS>() {
                nodes += 1;
            } else if kind == TypeId::of::<CCVS>() {
                element
                    .as_any()
                    .downcast_ref::<CCVS>()?
                    .sense_source_name
                    .as_ref()?;
                nodes += 1;
            } else if kind == TypeId::of::<CCCS>() {
                element
                    .as_any()
                    .downcast_ref::<CCCS>()?
                    .sense_source_name
                    .as_ref()?;
            } else if kind == TypeId::of::<Capacitor>() {
                let cap = element.as_any().downcast_ref::<Capacitor>()?;
                if cap.value != 0. && cap.node_p != cap.node_n {
                    reactive.push(Reactive::Cap(cap.node_p, cap.node_n, cap.value));
                }
            } else if kind == TypeId::of::<Inductor>() {
                let coil = element.as_any().downcast_ref::<Inductor>()?;
                if !coil.value.is_finite() || coil.value < 0. {
                    return None;
                }
                // A zero-valued inductor still has a current unknown.
                nodes += 1;
                if coil.value != 0. {
                    reactive.push(Reactive::Coil(coil));
                }
            } else if kind == TypeId::of::<MutualInductor>() {
                coupled = true;
                reactive.push(Reactive::Pair(element.as_any().downcast_ref()?));
            } else if kind == TypeId::of::<Diode>() {
                let diode = element.as_any().downcast_ref::<Diode>()?;
                // With storage, positive Rs gets a private anode. Malformed
                // Rs can instead take a frequency-dependent terminal stamp.
                if !bias?.diode_state(id)?.voltage.is_finite()
                    || !diode.rs.is_finite()
                    || diode.rs < 0.
                    || !diode.valid_temperature_model()
                {
                    return None;
                }
                if diode.has_storage() {
                    nodes += usize::from(diode.rs > 0.);
                    reactive.push(Reactive::Junction(id));
                }
            } else if kind == TypeId::of::<JFET>() {
                let j = element.as_any().downcast_ref::<JFET>()?;
                // DC records the limited gate voltages in physical GS, GD
                // order, including when the channel is reversed.
                let gate = *bias?.fet_junction_biases.get(&id)?;
                if !gate.into_iter().all(f64::is_finite)
                    || j.model.rd != 0.
                    || j.model.rs != 0.
                    || !j.model.valid_temperature_model()
                {
                    return None;
                }
                add_storage(&mut reactive, j.ac_capacitances(gate))?;
            } else if kind == TypeId::of::<Mosfet>() {
                let m = element.as_any().downcast_ref::<Mosfet>()?;
                let state = bias?;
                let channel = state.mosfet_state(id)?;
                let body = state.mosfet_body_bias(id, channel);
                if ![channel.vgs, channel.vds, channel.vbs]
                    .into_iter()
                    .chain(body)
                    .all(f64::is_finite)
                    || !m.model.valid_temperature_model()
                {
                    return None;
                }
                add_storage(&mut reactive, m.ac_capacitances(body))?;
            } else if kind != TypeId::of::<Resistor>()
                && kind != TypeId::of::<CurrentSource>()
                && kind != TypeId::of::<VCCS>()
            {
                return None;
            }
        }
        if reactive.is_empty() || !config.should_use_sparse(nodes) {
            return None;
        }

        // At zero frequency all dynamic terms vanish. Use the existing
        // stamper for the static system, including temperature, source
        // phases, branch registration, device validation and gmin.
        let matrix = match bias {
            Some(state) => MNAMatrixComplex::stamp_ac_operating_point(circuit, 0., state),
            None => MNAMatrixComplex::stamp_ac(circuit, 0.),
        };
        let mut equations = matrix.into_checked_equations().ok()?;
        if equations.num_nodes != nodes {
            return None;
        }
        // K cards can precede both windings. Index only live native coils
        // using the actual branch registry, which also contains V sources.
        let mut windings = Vec::new();
        if coupled {
            windings.resize(nodes - equations.node_unknowns, None);
            for device in &reactive {
                if let Reactive::Coil(coil) = device {
                    let branch = equations.branch_current_index(&coil.name)?;
                    windings[branch - equations.node_unknowns] = Some(coil.value);
                }
            }
        }
        let mut fixed = std::mem::take(&mut equations.matrix_entries);
        let mut contributions = Vec::new();
        for device in reactive {
            let value = match device {
                Reactive::Cap(p, n, c) => {
                    // Use the ordinary pin and ground rules to reserve slots.
                    equations.stamp_capacitor(p, n, 1.);
                    c
                }
                Reactive::Junction(id) => {
                    // The static stamp already includes Rs and the intrinsic
                    // conductance. Use the same intrinsic terminals for dQ/dV.
                    let diode = circuit.elements()[id].as_any().downcast_ref::<Diode>()?;
                    let anode = if diode.rs > 0. {
                        equations.diode_anode(id)?
                    } else {
                        diode.node_p
                    };
                    let vd = bias?.diode_state(id)?.voltage;
                    let (_, c) = diode.small_signal_junction(vd);
                    if !c.is_finite() || c < 0. {
                        return None;
                    }
                    if c == 0. {
                        continue;
                    }
                    equations.stamp_capacitor(anode, diode.node_n, 1.);
                    c
                }
                Reactive::Coil(coil) => {
                    // The static stamp already has both signed incidences.
                    // Only the diagonal in Vp - Vn - jωL I = 0 changes.
                    let branch = equations.branch_current_index(&coil.name)?;
                    equations.add_matrix(branch, branch, -Complex64::i());
                    coil.value
                }
                Reactive::Pair(pair) => {
                    // Taking each winding once restricts the plan to disjoint
                    // pairs. Pairwise checks cannot establish passivity of
                    // a larger group. Leave edited or stale M stamps alone.
                    let a = equations.branch_current_index(&pair.inductor1_name)?;
                    let b = equations.branch_current_index(&pair.inductor2_name)?;
                    let l1 = windings[a - equations.node_unknowns].take()?;
                    let l2 = windings[b - equations.node_unknowns].take()?;
                    let stored = pair.mutual_inductance?;
                    if stored != MutualInductor::pair_value(l1, l2, pair.coupling_factor)? {
                        return None;
                    }
                    if stored == 0. {
                        continue;
                    }
                    equations.add_matrix(a, b, -Complex64::i());
                    equations.add_matrix(b, a, -Complex64::i());
                    stored
                }
            };
            for (coordinate, unit) in equations.matrix_entries.drain() {
                fixed.entry(coordinate).or_insert(Complex64::ZERO);
                contributions.push((coordinate, unit.im * value));
            }
        }
        // A nonzero transit time can yield no capacitance at this bias.
        if contributions.is_empty() {
            return None;
        }
        let mut coordinates: Vec<_> = fixed.keys().copied().collect();
        coordinates.sort_unstable_by_key(|&(row, col)| (col, row));
        let mut starts = vec![0; nodes + 1];
        let mut rows = Vec::with_capacity(coordinates.len());
        let mut base = Vec::with_capacity(coordinates.len());
        for &(row, col) in &coordinates {
            starts[col + 1] += 1;
            rows.push(row);
            base.push(fixed[&(row, col)]);
        }
        for col in 0..nodes {
            starts[col + 1] += starts[col];
        }
        let mut reactive_slots = Vec::with_capacity(contributions.len());
        for ((row, col), coefficient) in contributions {
            let index = starts[col]
                + rows[starts[col]..starts[col + 1]]
                    .binary_search(&row)
                    .ok()?;
            reactive_slots.push((index, coefficient));
        }
        let columns = CachedSymbolic::for_columns(nodes, starts, rows).ok()?;
        Some(Self {
            equations,
            #[cfg(feature = "experimental-ac-scalar")]
            scalar: scalar::ScalarPlan::compile(columns.pattern()),
            columns,
            base,
            reactive_slots,
        })
    }

    fn coefficients(&self, omega: f64) -> Result<Vec<Complex64>> {
        let mut values = self.base.clone();
        // Keep the original device order when several capacitors contribute
        // to one slot. Pre-summing capacitances changes floating point results.
        for &(slot, coefficient) in &self.reactive_slots {
            values[slot].im += omega * coefficient;
        }
        if values.iter().any(|v| !v.is_finite()) {
            if let Some((row, col, _)) = self
                .columns
                .ac_entries(&values)
                .find(|(_, _, v)| !v.is_finite())
            {
                return Err(SpicError::Solver(format!(
                    "non-finite AC matrix entry ({row}, {col})"
                )));
            }
        }
        Ok(values)
    }

    pub(crate) fn solve(
        &self,
        omega: f64,
        workspace: &mut SparseSolver,
    ) -> Result<DVector<Complex64>> {
        let values = self.coefficients(omega)?;
        let point = Point {
            plan: self,
            values: &values,
        };
        #[cfg(feature = "experimental-ac-scalar")]
        if let Some(scalar) = &self.scalar {
            // A failed shortcut must never replace an ordinary solution or
            // diagnostic. This includes a pivot that vanished at this point.
            if let Ok(solution) = scalar.solve(&point) {
                return Ok(solution);
            }
        }

        // The structural pattern includes reactive slots even at DC. Factoring
        // explicit zeros can change the ordering and move a floating common
        // mode. Match the ordinary solver's active coordinates exactly when
        // a slot vanishes (DC, cancellation, underflow), retaining the full
        // plan for subsequent frequencies.
        if values.contains(&Complex64::ZERO) {
            let solve = workspace
                .factor_complex_entries(self.equations.num_nodes, point.sparse_entries())?;
            return solve_ac_verified(&point, |rhs| Ok(solve(rhs)));
        }
        let solve = self.columns.factor_ac(&values)?;
        solve_ac_verified(&point, |rhs| Ok(solve(rhs)))
    }
}

struct Point<'a> {
    plan: &'a AcPlan,
    values: &'a [Complex64],
}

impl AcSystem for Point<'_> {
    fn rhs(&self) -> &DVector<Complex64> {
        &self.plan.equations.rhs
    }

    fn sparse_entries(&self) -> impl Iterator<Item = (usize, usize, Complex64)> + '_ {
        self.plan.columns.ac_entries(self.values)
    }

    fn correction_entries(&self) -> impl Iterator<Item = (usize, usize, Complex64)> + '_ {
        // The compiled layout already traverses columns in order.
        self.sparse_entries()
    }
}

// Normalize before complex division so squaring the pivot neither
// overflows nor underflows. Callers exclude zero pivots.
#[cfg(any(test, feature = "experimental-ac-scalar"))]
fn divide(rhs: Complex64, pivot: Complex64) -> Complex64 {
    if pivot.im == 0. {
        return rhs / pivot.re;
    }
    let scale = pivot.re.abs().max(pivot.im.abs());
    (rhs / scale) / (pivot / scale)
}
