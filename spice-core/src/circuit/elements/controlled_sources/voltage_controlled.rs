use super::super::*;
use num_complex::Complex64;
use std::any::Any;

pub struct VCVS {
    pub name: String,
    pub node_p: usize,
    pub node_n: usize,
    pub node_ctrl_p: usize,
    pub node_ctrl_n: usize,
    pub gain: f64,
}

impl VCVS {
    pub fn new(
        name: impl Into<String>,
        node_p: usize,
        node_n: usize,
        node_ctrl_p: usize,
        node_ctrl_n: usize,
        gain: f64,
    ) -> Self {
        Self {
            name: name.into(),
            node_p,
            node_n,
            node_ctrl_p,
            node_ctrl_n,
            gain,
        }
    }

    fn stamp_branch(&self, branch: usize, nodes: usize, mut add: impl FnMut(usize, usize, f64)) {
        // The positive branch current flows from p to n. Its equation
        // constrains V(p,n) = gain * V(cp,cn), with zero series impedance.
        for (node, sign) in [(self.node_p, 1.0), (self.node_n, -1.0)] {
            if node != 0 && node <= nodes {
                add(node - 1, branch, sign);
                add(branch, node - 1, sign);
            }
        }
        for (node, coefficient) in [
            (self.node_ctrl_p, -self.gain),
            (self.node_ctrl_n, self.gain),
        ] {
            if node != 0 && node <= nodes {
                add(branch, node - 1, coefficient);
            }
        }
    }
}

impl Element for VCVS {
    fn element_type(&self) -> ElementType {
        ElementType::VCVS
    }

    fn get_nodes(&self) -> Vec<usize> {
        vec![self.node_p, self.node_n, self.node_ctrl_p, self.node_ctrl_n]
    }

    fn get_name(&self) -> &str {
        &self.name
    }

    fn stamp_dc(&self, eq: &mut crate::stamping::EquationSystem) {
        let branch = eq.register_branch_current(&self.name);
        self.stamp_branch(branch, eq.node_unknowns, |row, col, value| {
            eq.add_matrix(row, col, value);
        });
    }

    fn stamp_ac(&self, eq: &mut crate::stamping::ComplexEquationSystem, _omega: f64) {
        let branch = eq.register_branch_current(&self.name);
        self.stamp_branch(branch, eq.node_unknowns, |row, col, value| {
            eq.add_matrix(row, col, value.into());
        });
    }

    fn stamp_transient(
        &self,
        eq: &mut crate::stamping::EquationSystem,
        _dt: f64,
        _state: &ElementState,
    ) {
        self.stamp_dc(eq);
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[derive(Debug, Clone)]
pub struct VCCS {
    pub name: String,
    pub node_p: usize,
    pub node_n: usize,
    pub node_ctrl_p: usize,
    pub node_ctrl_n: usize,
    pub transconductance: f64,
}

impl VCCS {
    pub fn new(
        name: impl Into<String>,
        node_p: usize,
        node_n: usize,
        node_ctrl_p: usize,
        node_ctrl_n: usize,
        transconductance: f64,
    ) -> Self {
        Self {
            name: name.into(),
            node_p,
            node_n,
            node_ctrl_p,
            node_ctrl_n,
            transconductance,
        }
    }
}

impl Element for VCCS {
    fn element_type(&self) -> ElementType {
        ElementType::VCCS
    }

    fn get_nodes(&self) -> Vec<usize> {
        vec![self.node_p, self.node_n, self.node_ctrl_p, self.node_ctrl_n]
    }

    fn get_name(&self) -> &str {
        &self.name
    }

    fn stamp_dc(&self, eq: &mut crate::stamping::EquationSystem) {
        let n = eq.num_nodes;
        let gm = self.transconductance;

        if self.node_p > 0 && self.node_ctrl_p > 0 && self.node_p <= n && self.node_ctrl_p <= n {
            let idx_p = self.node_p - 1;
            let idx_cp = self.node_ctrl_p - 1;
            eq.add_matrix(idx_p, idx_cp, gm);
        }
        if self.node_p > 0 && self.node_ctrl_n > 0 && self.node_p <= n && self.node_ctrl_n <= n {
            let idx_p = self.node_p - 1;
            let idx_cn = self.node_ctrl_n - 1;
            eq.add_matrix(idx_p, idx_cn, -(gm));
        }
        if self.node_n > 0 && self.node_ctrl_p > 0 && self.node_n <= n && self.node_ctrl_p <= n {
            let idx_n = self.node_n - 1;
            let idx_cp = self.node_ctrl_p - 1;
            eq.add_matrix(idx_n, idx_cp, -(gm));
        }
        if self.node_n > 0 && self.node_ctrl_n > 0 && self.node_n <= n && self.node_ctrl_n <= n {
            let idx_n = self.node_n - 1;
            let idx_cn = self.node_ctrl_n - 1;
            eq.add_matrix(idx_n, idx_cn, gm);
        }
    }

    fn stamp_ac(&self, eq: &mut crate::stamping::ComplexEquationSystem, _omega: f64) {
        let gm = Complex64::new(self.transconductance, 0.0);
        let n = eq.num_nodes;

        // An ideal VCCS has zero output admittance. Only its control
        // voltage contributes to the two output KCL equations.
        if self.node_p > 0 && self.node_ctrl_p > 0 && self.node_p <= n && self.node_ctrl_p <= n {
            let idx_p = self.node_p - 1;
            let idx_cp = self.node_ctrl_p - 1;
            eq.add_matrix(idx_p, idx_cp, gm);
        }
        if self.node_p > 0 && self.node_ctrl_n > 0 && self.node_p <= n && self.node_ctrl_n <= n {
            let idx_p = self.node_p - 1;
            let idx_cn = self.node_ctrl_n - 1;
            eq.add_matrix(idx_p, idx_cn, -(gm));
        }
        if self.node_n > 0 && self.node_ctrl_p > 0 && self.node_n <= n && self.node_ctrl_p <= n {
            let idx_n = self.node_n - 1;
            let idx_cp = self.node_ctrl_p - 1;
            eq.add_matrix(idx_n, idx_cp, -(gm));
        }
        if self.node_n > 0 && self.node_ctrl_n > 0 && self.node_n <= n && self.node_ctrl_n <= n {
            let idx_n = self.node_n - 1;
            let idx_cn = self.node_ctrl_n - 1;
            eq.add_matrix(idx_n, idx_cn, gm);
        }
    }

    fn stamp_transient(
        &self,
        eq: &mut crate::stamping::EquationSystem,
        dt: f64,
        state: &ElementState,
    ) {
        self.stamp_dc(eq);
        let _ = (state, dt);
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}
