use super::*;
use num_complex::Complex64;
use std::any::Any;

pub struct JFET {
    pub name: String,
    pub node_d: usize,
    pub node_g: usize,
    pub node_s: usize,
    pub model: JFETModel,
}

#[derive(Debug, Clone)]
pub struct JFETModel {
    pub is: f64,
    pub beta: f64,
    pub lambda: f64,
    pub vto: f64,
    pub rd: f64,
    pub rs: f64,
    pub cgd: f64,
    pub cgs: f64,
    pub pb: f64,
}

impl Default for JFETModel {
    fn default() -> Self {
        Self {
            is: 1e-12,
            beta: 1e-4,
            lambda: 0.0,
            vto: -2.0,
            rd: 0.0,
            rs: 0.0,
            cgd: 1e-12,
            cgs: 1e-12,
            pb: 0.75,
        }
    }
}

impl JFET {
    pub fn new(name: impl Into<String>, node_d: usize, node_g: usize, node_s: usize) -> Self {
        Self {
            name: name.into(),
            node_d,
            node_g,
            node_s,
            model: JFETModel::default(),
        }
    }

    pub fn ids(&self, vgs: f64, vds: f64) -> (f64, f64, f64) {
        let beta = self.model.beta;
        let vto = self.model.vto;
        let lambda = self.model.lambda;

        let (ids, gm, gds) = if vgs < vto {
            (0.0, 0.0, 0.0)
        } else if vds < vgs - vto {
            let vgs_eff = vgs.max(vto);
            let ids = beta * (vgs_eff - vto - 0.5 * vds) * vds * (1.0 + lambda * vds);
            let gm = beta * vds * (1.0 + lambda * vds);
            let gds = beta * (vgs_eff - vto - vds) * (1.0 + lambda * vds)
                + beta * lambda * vds * (vgs_eff - vto - 0.5 * vds);
            (ids, gm, gds)
        } else {
            let vgs_eff = vgs.max(vto);
            let ids = beta * (vgs_eff - vto).powi(2) * (1.0 + lambda * vds);
            let gm = 2.0 * beta * (vgs_eff - vto) * (1.0 + lambda * vds);
            let gds = beta * lambda * (vgs_eff - vto).powi(2);
            (ids, gm, gds)
        };

        (ids, gm, gds)
    }
}

impl Element for JFET {
    fn element_type(&self) -> ElementType {
        ElementType::JFET
    }

    fn get_nodes(&self) -> Vec<usize> {
        vec![self.node_d, self.node_g, self.node_s]
    }

    fn get_name(&self) -> &str {
        &self.name
    }

    fn stamp_dc(&self, eq: &mut crate::stamping::EquationSystem) {
        let n = eq.num_nodes;
        let vgs = 0.0;
        let vds = 0.0;
        let (ids, _, gds) = self.ids(vgs, vds);

        let gd = gds + 1.0 / self.model.rd.max(1e-9);
        let gs = gds + 1.0 / self.model.rs.max(1e-9);

        if self.node_d > 0 && self.node_d <= n {
            let idx_d = self.node_d - 1;
            eq.add_matrix(idx_d, idx_d, gd);
        }
        if self.node_s > 0 && self.node_s <= n {
            let idx_s = self.node_s - 1;
            eq.add_matrix(idx_s, idx_s, gs);
        }
        if self.node_d > 0 && self.node_s > 0 && self.node_d <= n && self.node_s <= n {
            let idx_d = self.node_d - 1;
            let idx_s = self.node_s - 1;
            eq.add_matrix(idx_d, idx_s, -(gds));
            eq.add_matrix(idx_s, idx_d, -(gds));
        }

        if self.node_d > 0 && self.node_d <= n {
            let idx_d = self.node_d - 1;
            eq.add_rhs(idx_d, ids);
        }
        if self.node_s > 0 && self.node_s <= n {
            let idx_s = self.node_s - 1;
            eq.add_rhs(idx_s, -(ids));
        }
    }

    fn stamp_ac(&self, eq: &mut crate::stamping::ComplexEquationSystem, omega: f64) {
        let n = eq.num_nodes;
        let vgs = 0.0;
        let vds = 0.0;
        let (_, _, gds) = self.ids(vgs, vds);

        let cgd = self.model.cgd;
        let cgs = self.model.cgs;
        let yd = Complex64::new(gds, omega * cgd);
        let ys = Complex64::new(gds, omega * cgs);

        if self.node_d > 0 && self.node_d <= n {
            let idx_d = self.node_d - 1;
            eq.add_matrix(idx_d, idx_d, yd);
        }
        if self.node_s > 0 && self.node_s <= n {
            let idx_s = self.node_s - 1;
            eq.add_matrix(idx_s, idx_s, ys);
        }
        if self.node_d > 0 && self.node_s > 0 && self.node_d <= n && self.node_s <= n {
            let idx_d = self.node_d - 1;
            let idx_s = self.node_s - 1;
            eq.add_matrix(idx_d, idx_s, -(Complex64::new(gds, 0.0)));
            eq.add_matrix(idx_s, idx_d, -(Complex64::new(gds, 0.0)));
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
