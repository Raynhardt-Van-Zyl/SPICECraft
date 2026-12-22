use super::*;
use num_complex::Complex64;
use std::any::Any;

pub struct MutualInductor {
    pub name: String,
    pub inductor1_name: String,
    pub inductor2_name: String,
    pub coupling_factor: f64,
    pub mutual_inductance: Option<f64>,
}

impl MutualInductor {
    pub fn new(
        name: impl Into<String>,
        inductor1_name: impl Into<String>,
        inductor2_name: impl Into<String>,
        coupling_factor: f64,
    ) -> Self {
        Self {
            name: name.into(),
            inductor1_name: inductor1_name.into(),
            inductor2_name: inductor2_name.into(),
            coupling_factor: coupling_factor.clamp(-1.0, 1.0),
            mutual_inductance: None,
        }
    }

    pub fn with_mutual_inductance(mut self, mutual_inductance: f64) -> Self {
        self.mutual_inductance = Some(mutual_inductance);
        self
    }

    /// Derive the signed mutual inductance from validated positive windings.
    /// The compiled AC path checks the stored stamp against the same arithmetic
    /// used at assembly, since programmatic edits can change either winding.
    pub(crate) fn pair_value(l1: f64, l2: f64, coupling: f64) -> Option<f64> {
        if !(-1.0..=1.0).contains(&coupling) {
            return None;
        }
        // Avoid underflow and overflow in the intermediate product even when
        // the geometric mean itself is representable.
        let product = l1 * l2;
        let mean = if product.is_normal() {
            product.sqrt()
        } else {
            l1.sqrt() * l2.sqrt()
        };
        let mutual = coupling * mean;
        (mutual.is_finite() && (coupling == 0. || mutual != 0.)).then_some(mutual)
    }
}

impl Element for MutualInductor {
    fn element_type(&self) -> ElementType {
        ElementType::MutualInductor
    }

    fn get_nodes(&self) -> Vec<usize> {
        vec![0, 0]
    }

    fn get_name(&self) -> &str {
        &self.name
    }

    fn stamp_dc(&self, eq: &mut crate::stamping::EquationSystem) {
        let k = self.coupling_factor;
        let n1_idx = 0;
        let n2_idx = 0;
        let _ = (n1_idx, n2_idx, k);
        let _ = eq;
    }

    fn stamp_ac(&self, eq: &mut crate::stamping::ComplexEquationSystem, omega: f64) {
        let Some(mutual_inductance) = self.mutual_inductance else {
            return;
        };
        let Some(branch1_idx) = eq.branch_current_index(&self.inductor1_name) else {
            return;
        };
        let Some(branch2_idx) = eq.branch_current_index(&self.inductor2_name) else {
            return;
        };

        let impedance = Complex64::new(0.0, omega * mutual_inductance);
        eq.add_matrix(branch1_idx, branch2_idx, -impedance);
        eq.add_matrix(branch2_idx, branch1_idx, -impedance);
    }

    fn stamp_transient(
        &self,
        eq: &mut crate::stamping::EquationSystem,
        dt: f64,
        state: &ElementState,
    ) {
        let Some(mutual_inductance) = self.mutual_inductance else {
            return;
        };
        let Some(branch1_idx) = eq.branch_current_index(&self.inductor1_name) else {
            return;
        };
        let Some(branch2_idx) = eq.branch_current_index(&self.inductor2_name) else {
            return;
        };

        for (row, column, other) in [
            (branch1_idx, branch2_idx, &self.inductor2_name),
            (branch2_idx, branch1_idx, &self.inductor1_name),
        ] {
            let current = state
                .branch_currents
                .get(&other.to_ascii_lowercase())
                .copied()
                .unwrap_or(0.0);
            let model = state
                .integration
                .inductor(other, mutual_inductance, dt, current, true);
            eq.add_matrix(row, column, -model.slope);
            eq.add_rhs(row, -model.history());
        }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[derive(Debug, Clone)]
pub struct NonlinearMagneticCore {
    pub name: String,
    pub node_p: usize,
    pub node_n: usize,
    pub inductance: f64,
    pub coupling: f64,
    pub core_model: MagneticCoreModel,
}

#[derive(Debug, Clone)]
pub struct MagneticCoreModel {
    pub ms: f64,
    pub a: f64,
    pub c: f64,
    pub p: f64,
    pub area: f64,
    pub length: f64,
    pub turns: f64,
    pub initial_flux: f64,
}

impl Default for MagneticCoreModel {
    fn default() -> Self {
        Self {
            ms: 1e6,
            a: 30.0,
            c: 0.1,
            p: 1.0,
            area: 1e-4,
            length: 0.1,
            turns: 100.0,
            initial_flux: 0.0,
        }
    }
}

impl NonlinearMagneticCore {
    pub fn new(name: impl Into<String>, node_p: usize, node_n: usize, inductance: f64) -> Self {
        Self {
            name: name.into(),
            node_p,
            node_n,
            inductance,
            coupling: 1.0,
            core_model: MagneticCoreModel::default(),
        }
    }

    pub fn chan_h(&self, h: f64) -> f64 {
        let m = &self.core_model;
        let h_abs = h.abs();
        let sign = if h >= 0.0 { 1.0 } else { -1.0 };

        let mr = m.ms * m.c * h_abs / (m.c * h_abs + m.a);
        let anh = m.ms * (1.0 - m.c) * h_abs.powi(2) / (h_abs.powi(2) + m.a);

        (anh + mr) * sign * m.area
    }

    pub fn inverse_bh(&self, b_target: f64) -> f64 {
        let mut h = 0.0;
        let b_sign = if b_target >= 0.0 { 1.0 } else { -1.0 };
        let b_abs = b_target.abs();

        for _ in 0..10 {
            let b_calc = self.chan_h(h).abs();
            let error = b_calc - b_abs;
            if error.abs() < 1e-6 {
                return h * b_sign;
            }
            h += error * 0.1;
        }

        h * b_sign
    }

    pub fn flux_to_current(&self, flux: f64) -> f64 {
        let h = self.inverse_bh(flux / self.core_model.area);
        h * self.core_model.length / self.core_model.turns
    }

    pub fn current_to_flux_derivative(&self, i: f64) -> f64 {
        let h = i * self.core_model.turns / self.core_model.length;
        let _b = self.chan_h(h);
        let db_dh = self.core_model.ms
            * (self.core_model.c * self.core_model.a
                / (self.core_model.c * h.abs() + self.core_model.a).powi(2)
                + (1.0 - self.core_model.c) * 2.0 * h.abs()
                    / (h.abs().powi(2) + self.core_model.a));

        let didh = self.core_model.turns / self.core_model.length;
        didh / (db_dh * self.core_model.area / self.core_model.length)
    }
}

impl Element for NonlinearMagneticCore {
    fn element_type(&self) -> ElementType {
        ElementType::MutualInductor
    }

    fn get_nodes(&self) -> Vec<usize> {
        vec![self.node_p, self.node_n]
    }

    fn get_name(&self) -> &str {
        &self.name
    }

    fn stamp_dc(&self, eq: &mut crate::stamping::EquationSystem) {
        let n = eq.num_nodes;

        if self.node_p > 0 && self.node_p <= n {
            let idx_p = self.node_p - 1;
            eq.add_rhs(idx_p, 0.0);
        }
        if self.node_n > 0 && self.node_n <= n {
            let idx_n = self.node_n - 1;
            eq.add_rhs(idx_n, 0.0);
        }
    }

    fn stamp_ac(&self, eq: &mut crate::stamping::ComplexEquationSystem, omega: f64) {
        let n = eq.num_nodes;
        let l_eq = self.inductance;
        let l_inv = Complex64::new(0.0, -1.0 / (omega * l_eq));

        if self.node_p > 0 && self.node_p <= n {
            let idx_p = self.node_p - 1;
            eq.add_matrix(idx_p, idx_p, l_inv);
        }
        if self.node_n > 0 && self.node_n <= n {
            let idx_n = self.node_n - 1;
            eq.add_matrix(idx_n, idx_n, l_inv);
        }
        if self.node_p > 0 && self.node_n > 0 && self.node_p <= n && self.node_n <= n {
            let idx_p = self.node_p - 1;
            let idx_n = self.node_n - 1;
            eq.add_matrix(idx_p, idx_n, -(l_inv));
            eq.add_matrix(idx_n, idx_p, -(l_inv));
        }
    }

    fn stamp_transient(
        &self,
        eq: &mut crate::stamping::EquationSystem,
        dt: f64,
        state: &ElementState,
    ) {
        let n = eq.num_nodes;
        let l_eq = self.inductance;

        if let Some(i_old) = state.inductor_current_by_node(self.node_p) {
            let v_ind = self.inductance * (0.0 - i_old) / dt;
            let i_eq = i_old + v_ind / dt;

            if self.node_p > 0 && self.node_p <= n {
                let idx_p = self.node_p - 1;
                eq.add_matrix(idx_p, idx_p, l_eq);
            }
            if self.node_n > 0 && self.node_n <= n {
                let idx_n = self.node_n - 1;
                eq.add_matrix(idx_n, idx_n, l_eq);
            }
            if self.node_p > 0 && self.node_n > 0 && self.node_p <= n && self.node_n <= n {
                let idx_p = self.node_p - 1;
                let idx_n = self.node_n - 1;
                eq.add_matrix(idx_p, idx_n, -(l_eq));
                eq.add_matrix(idx_n, idx_p, -(l_eq));
            }

            if self.node_p > 0 && self.node_p <= n {
                let idx_p = self.node_p - 1;
                eq.add_rhs(idx_p, i_eq);
            }
            if self.node_n > 0 && self.node_n <= n {
                let idx_n = self.node_n - 1;
                eq.add_rhs(idx_n, -(i_eq));
            }
        }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn get_value(&self) -> f64 {
        self.inductance
    }
}
