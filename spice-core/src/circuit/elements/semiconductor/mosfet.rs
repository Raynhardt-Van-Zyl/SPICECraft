use super::*;
use num_complex::Complex64;
use std::any::Any;

pub struct Mosfet {
    pub name: String,
    pub node_d: usize,
    pub node_g: usize,
    pub node_s: usize,
    pub node_b: usize,
    pub model: MosfetModel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MosfetPolarity {
    Nmos,
    Pmos,
}

#[derive(Debug, Clone)]
pub struct MosfetModel {
    pub polarity: MosfetPolarity,
    pub vt0: f64,
    pub kp: f64,
    pub lambda: f64,
    pub gamma: f64,
    pub phi: f64,
    pub width: f64,
    pub length: f64,
}

impl Default for MosfetModel {
    fn default() -> Self {
        Self {
            polarity: MosfetPolarity::Nmos,
            vt0: 0.7,
            kp: 2e-5,
            lambda: 0.0,
            gamma: 0.0,
            phi: 0.6,
            width: 1e-5,
            length: 1e-6,
        }
    }
}

impl Mosfet {
    pub fn new(
        name: impl Into<String>,
        node_d: usize,
        node_g: usize,
        node_s: usize,
        node_b: usize,
    ) -> Self {
        Self {
            name: name.into(),
            node_d,
            node_g,
            node_s,
            node_b,
            model: MosfetModel::default(),
        }
    }

    pub fn ids(&self, vgs: f64, vds: f64, vbs: f64) -> (f64, f64, f64) {
        let polarity = match self.model.polarity {
            MosfetPolarity::Nmos => 1.0,
            MosfetPolarity::Pmos => -1.0,
        };
        let vgs_eff = polarity * vgs;
        let vds_eff = polarity * vds;
        let vbs_eff = polarity * vbs;
        let vt = self.model.vt0.abs()
            + self.model.gamma * (vbs_eff.abs().sqrt() - self.model.phi.sqrt());
        let beta = self.model.kp * self.model.width / self.model.length;

        let (ids, gm, gds) = if vgs_eff < vt {
            (0.0, 0.0, 0.0)
        } else if vds_eff < vgs_eff - vt {
            let ids = beta
                * (vgs_eff - vt - vds_eff / 2.0)
                * vds_eff
                * (1.0 + self.model.lambda * vds_eff);
            let gm = beta * vds_eff * (1.0 + self.model.lambda * vds_eff);
            let gds = beta * (vgs_eff - vt - vds_eff) * (1.0 + self.model.lambda * vds_eff)
                + beta * self.model.lambda * (vgs_eff - vt - vds_eff / 2.0) * vds_eff;
            (ids, gm, gds)
        } else {
            let ids = beta / 2.0 * (vgs_eff - vt).powi(2) * (1.0 + self.model.lambda * vds_eff);
            let gm = beta * (vgs_eff - vt) * (1.0 + self.model.lambda * vds_eff);
            let gds = beta / 2.0 * self.model.lambda * (vgs_eff - vt).powi(2);
            (ids, gm, gds)
        };

        (polarity * ids, gm, gds)
    }

    fn finite_conductance(gds: f64) -> f64 {
        if gds.is_finite() {
            gds.max(1e-12)
        } else {
            1e-12
        }
    }

    fn stamp_small_signal(
        &self,
        eq: &mut crate::stamping::ComplexEquationSystem,
        gm: f64,
        gds: f64,
    ) {
        // Match the DC model's linearization: dId = gm * dVgs + gds * dVds.
        let gds = if gds.is_finite() {
            Self::finite_conductance(gds)
        } else {
            gds
        };
        for (row, sign) in [(self.node_d, 1.0), (self.node_s, -1.0)] {
            if row == 0 {
                continue;
            }
            for (col, gain) in [
                (self.node_d, gds),
                (self.node_g, gm),
                (self.node_s, -(gds + gm)),
            ] {
                if col > 0 {
                    eq.add_matrix(row - 1, col - 1, Complex64::new(sign * gain, 0.0));
                }
            }
        }
    }

    fn stamp_linearized(
        &self,
        eq: &mut crate::stamping::EquationSystem,
        vgs: f64,
        vds: f64,
        vbs: f64,
    ) {
        let n = eq.num_nodes;
        let (ids, gm_raw, gds_raw) = self.ids(vgs, vds, vbs);
        let gm = if gm_raw.is_finite() { gm_raw } else { 0.0 };
        let gds = Self::finite_conductance(gds_raw);
        let i_eq = ids - gds * vds - gm * vgs;

        let idx_d = self.node_d.saturating_sub(1);
        let idx_g = self.node_g.saturating_sub(1);
        let idx_s = self.node_s.saturating_sub(1);

        if self.node_d > 0 && self.node_d <= n {
            eq.add_matrix(idx_d, idx_d, gds);
            if self.node_g > 0 && self.node_g <= n {
                eq.add_matrix(idx_d, idx_g, gm);
            }
            if self.node_s > 0 && self.node_s <= n {
                eq.add_matrix(idx_d, idx_s, -(gds + gm));
            }
            eq.add_rhs(idx_d, -i_eq);
        }

        if self.node_s > 0 && self.node_s <= n {
            eq.add_matrix(idx_s, idx_s, gds + gm);
            if self.node_d > 0 && self.node_d <= n {
                eq.add_matrix(idx_s, idx_d, -gds);
            }
            if self.node_g > 0 && self.node_g <= n {
                eq.add_matrix(idx_s, idx_g, -gm);
            }
            eq.add_rhs(idx_s, i_eq);
        }
    }
}

impl Element for Mosfet {
    fn element_type(&self) -> ElementType {
        ElementType::Mosfet
    }

    fn get_nodes(&self) -> Vec<usize> {
        vec![self.node_d, self.node_g, self.node_s, self.node_b]
    }

    fn get_name(&self) -> &str {
        &self.name
    }

    fn stamp_dc(&self, eq: &mut crate::stamping::EquationSystem) {
        self.stamp_linearized(eq, 0.0, 0.0, 0.0);
    }

    fn stamp_operating_point(
        &self,
        eq: &mut crate::stamping::EquationSystem,
        state: &ElementState,
        element_id: usize,
    ) {
        let mos_state = state
            .mosfet_state(element_id)
            .cloned()
            .unwrap_or_else(MosfetState::zero);
        self.stamp_linearized(eq, mos_state.vgs, mos_state.vds, mos_state.vbs);
    }

    fn stamp_ac(&self, eq: &mut crate::stamping::ComplexEquationSystem, _omega: f64) {
        let (_, gm, gds) = self.ids(0.0, 0.0, 0.0);
        self.stamp_small_signal(eq, gm, gds);
    }

    fn stamp_ac_operating_point(
        &self,
        eq: &mut crate::stamping::ComplexEquationSystem,
        omega: f64,
        state: &ElementState,
        element_id: usize,
    ) {
        if let Some(bias) = state.mosfet_state(element_id) {
            self.stamp_small_signal(eq, bias.gm, bias.gds);
        } else {
            self.stamp_ac(eq, omega);
        }
    }

    fn stamp_transient(
        &self,
        eq: &mut crate::stamping::EquationSystem,
        dt: f64,
        _state: &ElementState,
    ) {
        let mos_state = MosfetState::zero();
        self.stamp_linearized(eq, mos_state.vgs, mos_state.vds, mos_state.vbs);
        let _ = dt;
    }

    fn stamp_transient_for_element(
        &self,
        eq: &mut crate::stamping::EquationSystem,
        dt: f64,
        state: &ElementState,
        element_id: usize,
    ) {
        let mos_state = state
            .mosfet_state(element_id)
            .cloned()
            .unwrap_or_else(MosfetState::zero);
        self.stamp_linearized(eq, mos_state.vgs, mos_state.vds, mos_state.vbs);
        let _ = dt;
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}
