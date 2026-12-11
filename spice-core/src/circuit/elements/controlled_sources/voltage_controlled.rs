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
        let n = eq.num_nodes;
        let r_s = 1e-6;
        let g_s = 1.0 / r_s;

        let idx_p = self.node_p.saturating_sub(1);
        let idx_n = self.node_n.saturating_sub(1);
        let idx_cp = self.node_ctrl_p.saturating_sub(1);
        let idx_cn = self.node_ctrl_n.saturating_sub(1);

        if self.node_p > 0 && self.node_p <= n {
            eq.add_matrix(idx_p, idx_p, g_s);
        }
        if self.node_n > 0 && self.node_n <= n {
            eq.add_matrix(idx_n, idx_n, g_s);
        }
        if self.node_p > 0 && self.node_n > 0 && self.node_p <= n && self.node_n <= n {
            eq.add_matrix(idx_p, idx_n, -(g_s));
            eq.add_matrix(idx_n, idx_p, -(g_s));
        }

        if self.node_p > 0 && self.node_p <= n && self.node_ctrl_p > 0 && self.node_ctrl_p <= n {
            eq.add_matrix(idx_p, idx_cp, -(self.gain * g_s));
        }
        if self.node_p > 0 && self.node_p <= n && self.node_ctrl_n > 0 && self.node_ctrl_n <= n {
            eq.add_matrix(idx_p, idx_cn, self.gain * g_s);
        }
        if self.node_n > 0 && self.node_n <= n && self.node_ctrl_p > 0 && self.node_ctrl_p <= n {
            eq.add_matrix(idx_n, idx_cp, self.gain * g_s);
        }
        if self.node_n > 0 && self.node_n <= n && self.node_ctrl_n > 0 && self.node_ctrl_n <= n {
            eq.add_matrix(idx_n, idx_cn, -(self.gain * g_s));
        }

        if self.node_p > 0 && self.node_p <= n {
            eq.add_rhs(idx_p, 0.0);
        }
    }

    fn stamp_ac(&self, eq: &mut crate::stamping::ComplexEquationSystem, _omega: f64) {
        let n = eq.num_nodes;
        let r_s = 1e-6;
        let g_s = Complex64::new(1.0 / r_s, 0.0);

        let idx_p = self.node_p.saturating_sub(1);
        let idx_n = self.node_n.saturating_sub(1);
        let idx_cp = self.node_ctrl_p.saturating_sub(1);
        let idx_cn = self.node_ctrl_n.saturating_sub(1);

        if self.node_p > 0 && self.node_p <= n {
            eq.add_matrix(idx_p, idx_p, g_s);
        }
        if self.node_n > 0 && self.node_n <= n {
            eq.add_matrix(idx_n, idx_n, g_s);
        }
        if self.node_p > 0 && self.node_n > 0 && self.node_p <= n && self.node_n <= n {
            eq.add_matrix(idx_p, idx_n, -(g_s));
            eq.add_matrix(idx_n, idx_p, -(g_s));
        }

        let controlled_gain = Complex64::new(self.gain * g_s.re, 0.0);
        if self.node_p > 0 && self.node_p <= n && self.node_ctrl_p > 0 && self.node_ctrl_p <= n {
            eq.add_matrix(idx_p, idx_cp, -controlled_gain);
        }
        if self.node_p > 0 && self.node_p <= n && self.node_ctrl_n > 0 && self.node_ctrl_n <= n {
            eq.add_matrix(idx_p, idx_cn, controlled_gain);
        }
        if self.node_n > 0 && self.node_n <= n && self.node_ctrl_p > 0 && self.node_ctrl_p <= n {
            eq.add_matrix(idx_n, idx_cp, controlled_gain);
        }
        if self.node_n > 0 && self.node_n <= n && self.node_ctrl_n > 0 && self.node_ctrl_n <= n {
            eq.add_matrix(idx_n, idx_cn, -controlled_gain);
        }
        // let _ = omega;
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

        if self.node_p > 0 && self.node_p <= n {
            let idx_p = self.node_p - 1;
            eq.add_matrix(idx_p, idx_p, gm);
        }
        if self.node_n > 0 && self.node_n <= n {
            let idx_n = self.node_n - 1;
            eq.add_matrix(idx_n, idx_n, gm);
        }
        if self.node_p > 0 && self.node_n > 0 && self.node_p <= n && self.node_n <= n {
            let idx_p = self.node_p - 1;
            let idx_n = self.node_n - 1;
            eq.add_matrix(idx_p, idx_n, -(gm));
            eq.add_matrix(idx_n, idx_p, -(gm));
        }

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
        // let _ = omega;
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
