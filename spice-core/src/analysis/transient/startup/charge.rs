//! Initial charge conservation for semiconductor storage networks.
//!
//! Collapse ideal voltage links before considering the junctions. In a
//! tree each branch can retain its own initial voltage. In a loop those
//! voltages may conflict, but the net charge on each floating group is
//! conserved. A group can contain several different terminal voltages.

mod cuts;

use super::{
    junction_capacitors, voltage_paths::VoltagePaths, Circuit, DVector, Diode, ElementState,
    EquationSystem, Result, SpicError,
};
use crate::circuit::elements::{CapacitorKey, JunctionBranch};
use crate::stamping::IntrinsicNodes;

enum Storage<'a> {
    Junction(JunctionBranch),
    Diode(usize, &'a Diode),
}

impl Storage<'_> {
    fn pins(&self) -> (usize, usize) {
        match self {
            Self::Junction(j) => (j.p, j.n),
            Self::Diode(_, d) => (d.node_p, d.node_n),
        }
    }

    fn control(&self) -> Option<usize> {
        match self {
            Self::Junction(j) => j.control_node(),
            Self::Diode(..) => None,
        }
    }

    // Use the same limited junction voltages for the conductive and
    // stored-charge tangents throughout Newton iteration.
    fn limited_bias(&self, state: &ElementState) -> Option<(f64, f64)> {
        match self {
            Self::Diode(id, _) => state.diode_state(*id).map(|d| (d.voltage, 0.0)),
            Self::Junction(j) => match j.key {
                CapacitorKey::BaseEmitter(id) => state.bjt_state(id).map(|q| (q.vbe, q.vbc)),
                CapacitorKey::BaseCollector(id) => state.bjt_state(id).map(|q| (q.vbc, 0.0)),
                CapacitorKey::JfetGateSource(id) | CapacitorKey::BulkSource(id) => {
                    state.fet_junction_biases.get(&id).map(|v| (v[0], 0.0))
                }
                CapacitorKey::JfetGateDrain(id) | CapacitorKey::BulkDrain(id) => {
                    state.fet_junction_biases.get(&id).map(|v| (v[1], 0.0))
                }
                _ => None,
            },
        }
    }

    fn linearize(&self, voltage: f64, control: f64) -> (f64, f64, f64) {
        match self {
            Self::Junction(j) => j.linearize(voltage, control),
            Self::Diode(_, d) => {
                let (q, c) = d.storage_charge(voltage);
                (q, c, 0.0)
            }
        }
    }
}

struct Term<'a> {
    storage: Storage<'a>,
    initial: f64,
    initial_bias: (f64, f64),
    rows: Vec<(usize, f64)>,
}

#[derive(Default)]
pub(super) struct ChargeBalance<'a> {
    currents: Vec<(usize, usize)>,
    terms: Vec<Term<'a>>,
}

impl<'a> ChargeBalance<'a> {
    pub(super) fn compile(
        circuit: &'a Circuit,
        intrinsic: &IntrinsicNodes,
        paths: &mut VoltagePaths<'_>,
        clamps: &mut Vec<(usize, usize, f64)>,
    ) -> Result<Self> {
        let mut storage = Vec::new();
        for (id, element) in circuit.elements().iter().enumerate() {
            if let Some(d) = element.as_any().downcast_ref::<Diode>() {
                if d.has_storage() {
                    if !circuit.initial_difference(d.node_p, d.node_n).is_finite() {
                        return Err(invalid_charge());
                    }
                    // A series resistor isolates the internal junction from
                    // instantaneous charge sharing at the external terminals.
                    if d.rs == 0.0 {
                        storage.push(Storage::Diode(id, d));
                    }
                }
            }
            let branches = junction_capacitors(element.as_ref(), id, intrinsic.of(id));
            storage.extend(branches.map(Storage::Junction));
        }
        if storage.is_empty() {
            return Ok(Self::default());
        }

        // An initial voltage between two terminals sets the junction behind
        // the series resistances, as for a diode.
        let public = circuit.node_count();
        let nodes = public + intrinsic.private_count();
        let terminals: Vec<_> = (0..public)
            .chain(intrinsic.private_terminals().map(|(_, _, node)| node))
            .collect();
        let initial_difference =
            |p: usize, n: usize| circuit.initial_difference(terminals[p], terminals[n]);
        let pins = storage.iter().flat_map(|branch| {
            let (p, n) = branch.pins();
            [p, n]
        });
        let group = paths.storage_groups(pins, clamps)?;
        let mut terms = Vec::new();
        for storage in storage {
            let (p, n) = storage.pins();
            if p >= nodes || n >= nodes || !initial_difference(p, n).is_finite() {
                return Err(invalid_charge());
            }
            if group[p] == group[n] {
                continue;
            }
            let voltage = initial_difference(p, n);
            let control = storage.control().map_or(0.0, |c| initial_difference(p, c));
            let (initial, c, cross) = storage.linearize(voltage, control);
            if !initial.is_finite() || !c.is_finite() || !cross.is_finite() {
                return Err(invalid_charge());
            }
            terms.push((
                c.abs().max(cross.abs()),
                (group[p], group[n]),
                Term {
                    storage,
                    initial,
                    initial_bias: (voltage, control),
                    rows: Vec::new(),
                },
            ));
        }
        terms.sort_by(|a, b| b.0.total_cmp(&a.0));
        let ports: Vec<_> = terms.iter().map(|(_, pins, _)| *pins).collect();
        let mut balance = Self::default();
        for cut in cuts::build(nodes, &ports)? {
            let edge = &mut terms[cut.tree_edge].2;
            let (p, n) = edge.storage.pins();
            if cut.crossings.is_empty() {
                // No other branch can exchange charge across this cut.
                clamps.push((p, n, edge.initial_bias.0));
                continue;
            }
            let row = balance.currents.len();
            balance.currents.push((p, n));
            edge.rows.push((row, 1.0));
            for (index, sign) in cut.crossings {
                terms[index].2.rows.push((row, sign));
            }
        }
        balance.terms = terms
            .into_iter()
            .map(|(_, _, term)| term)
            .filter(|term| !term.rows.is_empty())
            .collect();
        Ok(balance)
    }

    pub(super) fn stamp(
        &self,
        eq: &mut EquationSystem,
        state: &ElementState,
        previous: Option<&DVector<f64>>,
    ) -> Result<()> {
        if self.currents.is_empty() {
            return Ok(());
        }
        let offset = eq.num_nodes;
        let mut scales = vec![0.0_f64; self.currents.len()];
        // The tree currents span independent charge transfers. Their KCL
        // columns are temporary, like the currents for explicit IC clamps.
        for &(p, n) in &self.currents {
            let column = eq.add_auxiliary_unknown();
            for (node, sign) in [(p, 1.0), (n, -1.0)] {
                if node != 0 {
                    eq.add_matrix(node - 1, column, sign);
                }
            }
        }
        for term in &self.terms {
            let (p, n) = term.storage.pins();
            let collector = term.storage.control();
            let (v, control) = if let Some(limited) = term.storage.limited_bias(state) {
                limited
            } else if let Some(solution) = previous {
                let voltage = |node| super::super::TransientAnalysis::node_voltage(solution, node);
                (
                    voltage(p) - voltage(n),
                    collector.map_or(0.0, |node| voltage(p) - voltage(node)),
                )
            } else {
                term.initial_bias
            };
            let (q, c, cross) = term.storage.linearize(v, control);
            // Linearize Q(V) − Q(IC). Forward BJT charge can
            // depend on the base-collector voltage as well.
            let rhs = c.mul_add(v, cross.mul_add(control, term.initial - q));
            if !rhs.is_finite() || !c.is_finite() || !cross.is_finite() {
                return Err(invalid_charge());
            }
            for &(index, sign) in &term.rows {
                scales[index] = scales[index].max(c.abs()).max(cross.abs());
                let row = offset + index;
                for (node, coefficient) in
                    [(p, c + cross), (n, -c), (collector.unwrap_or(0), -cross)]
                {
                    if node != 0 {
                        eq.add_matrix(row, node - 1, sign * coefficient);
                    }
                }
                eq.add_rhs(row, sign * rhs);
            }
        }
        // Express each charge equation in volts. Farad-scale coefficients
        // can be far smaller than the conductances in the same system.
        for (&(row, _), value) in &mut eq.matrix_entries {
            if row >= offset {
                *value /= scales[row - offset];
            }
        }
        for (index, scale) in scales.into_iter().enumerate() {
            if scale == 0.0 {
                return Err(SpicError::Analysis(
                    "junction charge has zero differential capacitance at startup".into(),
                ));
            }
            eq.rhs[offset + index] /= scale;
        }
        Ok(())
    }
}

fn invalid_charge() -> SpicError {
    SpicError::Analysis("non-finite junction IC or charge in .TRAN UIC".into())
}
