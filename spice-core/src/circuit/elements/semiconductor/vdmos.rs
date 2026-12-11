use super::*;
use num_complex::Complex64;
use std::any::Any;

#[derive(Debug, Clone)]
pub struct VDMOSModel {
    pub vth: f64,
    pub kp: f64,
    pub rdson: f64,
    pub rs: f64,
    pub rg: f64,
    pub is: f64,
    pub qg: f64,
    pub qgd: f64,
    pub qgs: f64,
    pub cgdmax: f64,
    pub cgdmin: f64,
    pub cgs: f64,
    pub cds: f64,
    pub tf: f64,
    pub tt: f64,
    pub tnmos: f64,
    pub tpmos: f64,
    pub kvt: f64,
    pub krdson: f64,
    pub isd: f64,
    pub nds: f64,
    pub trd: f64,
}

impl Default for VDMOSModel {
    fn default() -> Self {
        Self {
            vth: 2.0,
            kp: 60.0,
            rdson: 0.025,
            rs: 1e-6,
            rg: 1.0,
            is: 1e-12,
            qg: 1e-8,
            qgd: 1e-9,
            qgs: 1e-9,
            cgdmax: 1e-8,
            cgdmin: 1e-10,
            cgs: 1e-9,
            cds: 1e-9,
            tf: 10e-9,
            tt: 50e-9,
            tnmos: 1.0,
            tpmos: 1.0,
            kvt: -8e-3,
            krdson: 5e-3,
            isd: 1e-9,
            nds: 1.0,
            trd: 0.0,
        }
    }
}

#[derive(Debug, Clone)]
pub struct VDMOS {
    pub name: String,
    pub node_d: usize,
    pub node_g: usize,
    pub node_s: usize,
    pub node_b: usize,
    pub model: VDMOSModel,
    pub width: f64,
    pub length: f64,
}

impl VDMOS {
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
            model: VDMOSModel::default(),
            width: 1e-3,
            length: 1e-6,
        }
    }

    pub fn compute_ids(&self, vgs: f64, vds: f64, temperature: f64) -> (f64, f64, f64) {
        let m = &self.model;
        let tnom = 27.0;
        let dt = temperature - tnom;

        let vth = m.vth + m.kvt * dt;
        let rdson_t = m.rdson * (1.0 + m.krdson * dt);

        let beta = m.kp * self.width / self.length;

        let (ids, gm, gds) = if vgs < vth {
            (0.0, 0.0, 0.0)
        } else if vds < vgs - vth {
            let vgs_eff = vgs.max(vth);
            let vds_eff = vds.max(0.0);
            let ids = beta * (vgs_eff - vth - 0.5 * vds_eff) * vds_eff;
            let gm = beta * vds_eff;
            let gds = beta * (vgs_eff - vth - vds_eff);
            (ids, gm, gds)
        } else {
            let vgs_eff = vgs.max(vth);
            let ids = beta / 2.0 * (vgs_eff - vth).powi(2);
            let gm = beta * (vgs_eff - vth);
            let gds = 1.0 / rdson_t.max(1e-9);
            (ids, gm, gds)
        };

        let ids_rds = ids / (1.0 + rdson_t * gm);
        let gm_rds = gm / (1.0 + rdson_t * gm);
        let gds_final = gds / (1.0 + rdson_t * gm);

        (ids_rds, gm_rds, gds_final)
    }

    pub fn compute_charge(&self, vgs: f64, vgd: f64, _vds: f64) -> (f64, f64, f64, f64, f64, f64) {
        let m = &self.model;

        let vgd_eff = (-vgd).max(0.0);
        let vgs_eff = vgs.max(0.0);

        let cgd = if vgd_eff < m.cgdmax {
            m.cgdmin + (m.cgdmax - m.cgdmin) * (1.0 - vgd_eff / m.cgdmax)
        } else {
            m.cgdmin
        };

        let qgd_approx = m.qgd * (1.0 - (1.0 - vgd_eff / m.cgdmax).powi(2));
        let qgs = m.qgs * (vgs_eff / (m.vth * 2.0)).min(1.0);
        let qg_total = m.qg * (vgs_eff / (m.vth * 2.0)).min(1.0);

        let cgs = m.cgs;
        let cds = m.cds;

        (qgd_approx, qgs, qg_total, cgd, cgs, cds)
    }

    pub fn diode_current(&self, vsd: f64, temperature: f64) -> (f64, f64) {
        let m = &self.model;
        let vt = 26e-3 * (1.0 + (temperature - 27.0) / 273.0);
        let tnom = 27.0;
        let dt = temperature - tnom;

        let isd_t = m.isd * (1.0 + m.trd * dt / tnom);

        let exp_vsd = if vsd > -10.0 * vt {
            (vsd / (m.nds * vt)).exp()
        } else {
            0.0
        };

        let id = isd_t * (exp_vsd - 1.0);
        let gd = isd_t * exp_vsd / (m.nds * vt);

        (id, gd)
    }

    fn stamp_transient_with_state(
        &self,
        eq: &mut crate::stamping::EquationSystem,
        dt: f64,
        state: &ElementState,
        mos_state: MosfetState,
    ) {
        let n = eq.num_nodes;

        let temperature = state.capacitor_voltage_by_node(self.node_g).unwrap_or(27.0);
        let (ids, gm, gds) = self.compute_ids(mos_state.vgs, mos_state.vds, temperature);
        let gd = gm + gds;

        let cgd = self.model.cgdmax;
        let cgs = self.model.cgs;
        let cds = self.model.cds;

        let g_eq = (cgd + cgs + cds) / dt;

        if self.node_d > 0 && self.node_d <= n {
            let idx_d = self.node_d - 1;
            eq.add_matrix(idx_d, idx_d, gd + g_eq + 1.0 / self.model.rdson.max(1e-6));
        }
        if self.node_s > 0 && self.node_s <= n {
            let idx_s = self.node_s - 1;
            eq.add_matrix(idx_s, idx_s, gd + g_eq + 1.0 / self.model.rs.max(1e-9));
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

        let (id_body, _) = self.diode_current(mos_state.vds, temperature);
        if self.node_s > 0 && self.node_s <= n {
            let idx_s = self.node_s - 1;
            eq.add_rhs(idx_s, -(id_body));
        }
    }
}

impl Element for VDMOS {
    fn element_type(&self) -> ElementType {
        ElementType::VDMOS
    }

    fn get_nodes(&self) -> Vec<usize> {
        vec![self.node_d, self.node_g, self.node_s, self.node_b]
    }

    fn get_name(&self) -> &str {
        &self.name
    }

    fn stamp_dc(&self, eq: &mut crate::stamping::EquationSystem) {
        let n = eq.num_nodes;
        let vgs = 0.0;
        let vds = 0.0;
        let (ids, gm, gds) = self.compute_ids(vgs, vds, 27.0);

        let rg = self.model.rg;
        let rs = self.model.rs;

        let gd = gm + gds + 1.0 / rs.max(1e-9);

        if self.node_d > 0 && self.node_d <= n {
            let idx_d = self.node_d - 1;
            eq.add_matrix(idx_d, idx_d, gd + 1.0 / self.model.rdson.max(1e-6));
        }
        if self.node_s > 0 && self.node_s <= n {
            let idx_s = self.node_s - 1;
            eq.add_matrix(idx_s, idx_s, gd + 1.0 / rs.max(1e-9));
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

        let vsd = 0.7;
        let (id_body, _gd_body) = self.diode_current(vsd, 27.0);
        if self.node_s > 0 && self.node_s <= n {
            let idx_s = self.node_s - 1;
            eq.add_rhs(idx_s, -(id_body));
        }
        let _ = rg;
    }

    fn stamp_ac(&self, eq: &mut crate::stamping::ComplexEquationSystem, omega: f64) {
        let n = eq.num_nodes;
        let vgs = 0.0;
        let vds = 0.0;
        let (_, gm, gds) = self.compute_ids(vgs, vds, 27.0);

        let cgd = self.model.cgdmax;
        let cgs = self.model.cgs;
        let _cds = self.model.cds;

        let gd = gm + gds;
        let yd = Complex64::new(gd, omega * cgd);
        let ys = Complex64::new(gd, omega * cgs);
        let yg = Complex64::new(0.0, omega * (cgd + cgs));

        if self.node_d > 0 && self.node_d <= n {
            let idx_d = self.node_d - 1;
            eq.add_matrix(idx_d, idx_d, yd);
        }
        if self.node_s > 0 && self.node_s <= n {
            let idx_s = self.node_s - 1;
            eq.add_matrix(idx_s, idx_s, ys);
        }
        if self.node_g > 0 && self.node_g <= n {
            let idx_g = self.node_g - 1;
            eq.add_matrix(idx_g, idx_g, yg);
        }
        if self.node_d > 0 && self.node_s > 0 && self.node_d <= n && self.node_s <= n {
            let idx_d = self.node_d - 1;
            let idx_s = self.node_s - 1;
            eq.add_matrix(idx_d, idx_s, -(Complex64::new(gd, 0.0)));
            eq.add_matrix(idx_s, idx_d, -(Complex64::new(gd, 0.0)));
        }
    }

    fn stamp_transient(
        &self,
        eq: &mut crate::stamping::EquationSystem,
        dt: f64,
        state: &ElementState,
    ) {
        let mos_state = MosfetState::zero();
        self.stamp_transient_with_state(eq, dt, state, mos_state);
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
        self.stamp_transient_with_state(eq, dt, state, mos_state);
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}
