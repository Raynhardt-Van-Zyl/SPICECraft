//! Identify independent time-zero voltage constraints. Independent sources
//! fix their terminal differences. A controlled drive may instead present a
//! finite impedance through current feedback elsewhere in the circuit.
use super::{stamp_voltage, Circuit, Inductor, MNAMatrix, Result, SpicError, VoltageSource};
use crate::circuit::elements::{
    BehavioralCurrentSource, BehavioralVoltageSource, CCCS, CCVS, VCVS,
};

#[derive(Clone)]
pub(super) struct Forest(Vec<usize>);

impl Forest {
    pub(super) fn new(nodes: usize) -> Self {
        Self((0..nodes).collect())
    }

    fn root(&mut self, mut node: usize) -> usize {
        while self.0[node] != node {
            self.0[node] = self.0[self.0[node]];
            node = self.0[node];
        }
        node
    }

    pub(super) fn join(&mut self, p: usize, n: usize) -> Result<bool> {
        if p >= self.0.len() || n >= self.0.len() {
            return Err(SpicError::Analysis(
                "invalid transient startup terminal".into(),
            ));
        }
        let a = self.root(p);
        let b = self.root(n);
        self.0[a] = b;
        Ok(a != b)
    }
}

pub(super) struct VoltagePaths<'a> {
    fixed: Forest,
    driven: Forest,
    feedback: Option<&'a MNAMatrix>,
}

impl<'a> VoltagePaths<'a> {
    /// `nodes` counts all nodes, including the private ones of transistors.
    pub(super) fn new(
        circuit: &Circuit,
        nodes: usize,
        uic: bool,
        matrix: &'a MNAMatrix,
    ) -> Result<Self> {
        let mut fixed = Forest::new(nodes);
        for element in circuit.elements() {
            let device = element.as_any();
            if let Some(v) = device.downcast_ref::<VoltageSource>() {
                fixed.join(v.node_p, v.node_n)?;
            } else if !uic {
                if let Some(l) = device.downcast_ref::<Inductor>() {
                    fixed.join(l.node_p, l.node_n)?;
                }
            }
        }
        let mut driven = fixed.clone();
        let mut feedback = None;
        for element in circuit.elements() {
            let device = element.as_any();
            if let Some(e) = device.downcast_ref::<VCVS>() {
                driven.join(e.node_p, e.node_n)?;
            } else if let Some(h) = device.downcast_ref::<CCVS>() {
                if h.sense_source_name.is_some() {
                    driven.join(h.node_p, h.node_n)?;
                    feedback = Some(matrix);
                }
            } else if let Some(b) = device.downcast_ref::<BehavioralVoltageSource>() {
                if matrix.eq.branch_current_index(&b.name).is_some() {
                    driven.join(b.node_p, b.node_n)?;
                    feedback = Some(matrix);
                }
            } else if device.is::<CCCS>() || device.is::<BehavioralCurrentSource>() {
                feedback = Some(matrix);
            }
        }
        Ok(Self {
            fixed,
            driven,
            feedback,
        })
    }

    pub(super) fn join(
        &mut self,
        p: usize,
        n: usize,
        clamps: &[(usize, usize, f64)],
    ) -> Result<bool> {
        if !self.fixed.join(p, n)? {
            return Ok(false);
        }
        if self.driven.join(p, n)? {
            return Ok(true);
        }
        self.can_change(p, n, clamps)
    }

    /// Terminals linked by an ideal voltage can exchange impulsive charge
    /// at startup. A resistive drive cannot supply that impulse.
    pub(super) fn storage_groups(
        &mut self,
        pins: impl Iterator<Item = usize>,
        clamps: &[(usize, usize, f64)],
    ) -> Result<Vec<usize>> {
        let nodes = self.fixed.0.len();
        if self.feedback.is_none() {
            return Ok((0..nodes).map(|node| self.driven.root(node)).collect());
        }
        // Probe at actual charge terminals. A zero-volt sense source in
        // series with a drive can make its load port resistive even when
        // probing directly at the driver's output would show a stiff source.
        let mut representatives = vec![Vec::new(); nodes];
        let mut seen = vec![false; nodes];
        for p in std::iter::once(0).chain(pins) {
            if p >= nodes {
                return Err(SpicError::Analysis(
                    "invalid transient storage terminal".into(),
                ));
            }
            let root = self.fixed.root(p);
            if seen[root] {
                continue;
            }
            seen[root] = true;
            let ports = &mut representatives[self.driven.root(p)];
            let mut joined = false;
            for &n in ports.iter() {
                if !self.can_change(p, n, clamps)? {
                    self.fixed.join(p, n)?;
                    joined = true;
                    break;
                }
            }
            if !joined {
                ports.push(p);
            }
        }
        Ok((0..nodes).map(|node| self.fixed.root(node)).collect())
    }

    fn can_change(&self, p: usize, n: usize, clamps: &[(usize, usize, f64)]) -> Result<bool> {
        let Some(matrix) = self.feedback else {
            return Ok(false);
        };

        // Only a loop through a controlled drive needs this test. Suppress
        // independent drives and previously fixed voltages, then see whether
        // the linearized network admits a unit change across this port. This
        // includes indirect feedback, e.g. E driven by a B sensing I(E).
        // A pure voltage constraint leaves the new loop current undetermined.
        let mut probe = matrix.clone();
        probe.eq.rhs.fill(0.0);
        for &(a, b, _) in clamps {
            stamp_voltage(&mut probe.eq, a, b, 0.0);
        }
        stamp_voltage(&mut probe.eq, p, n, 1.0);
        match probe.solve_dc() {
            Ok(_) => Ok(true),
            Err(SpicError::SingularMatrix) => Ok(false),
            Err(error) => Err(error),
        }
    }
}
