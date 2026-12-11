use super::*;
use num_complex::Complex64;
use std::any::Any;

pub struct Diode {
    pub name: String,
    pub node_p: usize,
    pub node_n: usize,
    pub is: f64,
    pub vt: f64,
    pub n: f64,
    pub rs: f64,
}

impl Diode {
    pub fn new(name: impl Into<String>, node_p: usize, node_n: usize) -> Self {
        Self {
            name: name.into(),
            node_p,
            node_n,
            is: IS,
            vt: VT,
            n: N,
            rs: 0.0,
        }
    }

    pub fn with_params(
        name: impl Into<String>,
        node_p: usize,
        node_n: usize,
        is: f64,
        vt: f64,
        n: f64,
        rs: f64,
    ) -> Self {
        Self {
            name: name.into(),
            node_p,
            node_n,
            is,
            vt,
            n,
            rs: rs.max(0.0),
        }
    }

    pub fn shockley(&self, vd: f64) -> (f64, f64) {
        if self.rs <= 0.0 {
            return self.junction_shockley(vd);
        }

        let mut vj = vd.clamp(-1.0, 0.9);
        for _ in 0..40 {
            let (id, gd) = self.junction_shockley(vj);
            let residual = vj + self.rs * id - vd;
            let derivative = 1.0 + self.rs * gd;
            let delta = residual / derivative.max(1e-18);
            vj = (vj - delta).clamp(-5.0, 1.2);
            if delta.abs() < 1e-12 {
                break;
            }
        }

        let (id, gd_junction) = self.junction_shockley(vj);
        let gd_terminal = gd_junction / (1.0 + self.rs * gd_junction).max(1e-18);
        (id, gd_terminal)
    }

    fn junction_shockley(&self, vd: f64) -> (f64, f64) {
        let vdt = (vd / (self.n * self.vt)).clamp(-80.0, 80.0);
        let exp_vdt = vdt.exp();
        let id = self.is * (exp_vdt - 1.0);
        let gd = self.is * exp_vdt / (self.n * self.vt);
        (id, gd)
    }

    fn stamp_linearized(&self, eq: &mut crate::stamping::EquationSystem, vd: f64) {
        let vd = vd.clamp(-5.0, 1.2);
        let n = eq.num_nodes;
        let (id, gd) = self.shockley(vd);

        if self.node_p > 0 && self.node_p <= n {
            let idx_p = self.node_p - 1;
            eq.add_matrix(idx_p, idx_p, gd);
        }
        if self.node_n > 0 && self.node_n <= n {
            let idx_n = self.node_n - 1;
            eq.add_matrix(idx_n, idx_n, gd);
        }
        if self.node_p > 0 && self.node_n > 0 && self.node_p <= n && self.node_n <= n {
            let idx_p = self.node_p - 1;
            let idx_n = self.node_n - 1;
            eq.add_matrix(idx_p, idx_n, -(gd));
            eq.add_matrix(idx_n, idx_p, -(gd));
        }

        let i_eq = id - gd * vd;
        if self.node_p > 0 && self.node_p <= n {
            let idx_p = self.node_p - 1;
            eq.add_rhs(idx_p, -i_eq);
        }
        if self.node_n > 0 && self.node_n <= n {
            let idx_n = self.node_n - 1;
            eq.add_rhs(idx_n, i_eq);
        }
    }
}

impl Element for Diode {
    fn element_type(&self) -> ElementType {
        ElementType::Diode
    }

    fn get_nodes(&self) -> Vec<usize> {
        vec![self.node_p, self.node_n]
    }

    fn get_name(&self) -> &str {
        &self.name
    }

    fn stamp_dc(&self, eq: &mut crate::stamping::EquationSystem) {
        self.stamp_linearized(eq, 0.7);
    }

    fn stamp_operating_point(
        &self,
        eq: &mut crate::stamping::EquationSystem,
        state: &ElementState,
        element_id: usize,
    ) {
        let vd = state
            .diode_state(element_id)
            .map(|s| s.voltage)
            .unwrap_or(0.7);
        self.stamp_linearized(eq, vd);
    }

    fn stamp_ac(&self, eq: &mut crate::stamping::ComplexEquationSystem, _omega: f64) {
        let n = eq.num_nodes;
        let vd = 0.7;
        let (_, gd) = self.shockley(vd);
        let yd = Complex64::new(gd, 0.0);

        if self.node_p > 0 && self.node_p <= n {
            let idx_p = self.node_p - 1;
            eq.add_matrix(idx_p, idx_p, yd);
        }
        if self.node_n > 0 && self.node_n <= n {
            let idx_n = self.node_n - 1;
            eq.add_matrix(idx_n, idx_n, yd);
        }
        if self.node_p > 0 && self.node_n > 0 && self.node_p <= n && self.node_n <= n {
            let idx_p = self.node_p - 1;
            let idx_n = self.node_n - 1;
            eq.add_matrix(idx_p, idx_n, -(yd));
            eq.add_matrix(idx_n, idx_p, -(yd));
        }
        // let _ = omega;
    }

    fn stamp_transient(
        &self,
        eq: &mut crate::stamping::EquationSystem,
        dt: f64,
        _state: &ElementState,
    ) {
        self.stamp_linearized(eq, 0.7);
        let _ = dt;
    }

    fn stamp_transient_for_element(
        &self,
        eq: &mut crate::stamping::EquationSystem,
        dt: f64,
        state: &ElementState,
        element_id: usize,
    ) {
        let vd = state
            .diode_state(element_id)
            .map(|s| s.voltage)
            .unwrap_or(0.7);
        self.stamp_linearized(eq, vd);
        let _ = dt;
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}
