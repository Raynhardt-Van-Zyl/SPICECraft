use super::*;
use num_complex::Complex64;
use std::any::Any;

pub const FNOM: f64 = 300.0;

#[derive(Debug, Clone)]
pub struct BSIM3Model {
    pub tox: f64,
    pub xj: f64,
    pub nch: f64,
    pub vth0: f64,
    pub vfb: f64,
    pub u0: f64,
    pub ua: f64,
    pub ub: f64,
    pub uc: f64,
    pub vdd: f64,
    pub cdsc: f64,
    pub cdscb: f64,
    pub cit: f64,
    pub nfactor: f64,
    pub xfnf: f64,
    pub vsat: f64,
    pub a0: f64,
    pub ags: f64,
    pub a1: f64,
    pub a2: f64,
    pub keta: f64,
    pub pclm: f64,
    pub pclmg: f64,
    pub pdibl1: f64,
    pub pdibl2: f64,
    pub pdiblb: f64,
    pub drout: f64,
    pub pvag: f64,
    pub dsub1: f64,
    pub dsub2: f64,
    pub rdsw: f64,
    pub rdw: f64,
    pub rsw: f64,
    pub ptwg: f64,
    pub prwg: f64,
    pub prwb: f64,
    pub cj: f64,
    pub pb: f64,
    pub cjsw: f64,
    pub mjsw: f64,
    pub cjswg: f64,
    pub mjswg: f64,
    pub pvth0: f64,
    pub prdsw: f64,
    pub pk2: f64,
    pub pk2s: f64,
    pub wint: f64,
    pub lint: f64,
    pub dll: f64,
    pub dlc: f64,
    pub dwc: f64,
    pub dwg: f64,
    pub binunit: f64,
    pub binned_length: Vec<f64>,
    pub binned_width: Vec<f64>,
    pub level: i32,
}

impl Default for BSIM3Model {
    fn default() -> Self {
        Self {
            tox: 1e-8,
            xj: 0.15e-6,
            nch: 1e17,
            vth0: 0.4,
            vfb: -0.8,
            u0: 400.0,
            ua: 1e-14,
            ub: 1e-19,
            uc: 1e-10,
            vdd: 2.5,
            cdsc: 2.4e-4,
            cdscb: 0.0,
            cit: 0.0,
            nfactor: 1.0,
            xfnf: 0.0,
            vsat: 1e7,
            a0: 0.0,
            ags: 0.0,
            a1: 0.0,
            a2: 1.0,
            keta: -0.047,
            pclm: 0.12,
            pclmg: 0.0,
            pdibl1: 0.3732,
            pdibl2: 0.02988,
            pdiblb: 0.0,
            drout: 0.56,
            pvag: 0.0,
            dsub1: 0.0,
            dsub2: 0.0,
            rdsw: 150.0,
            rdw: 0.0,
            rsw: 0.0,
            ptwg: 0.0,
            prwg: 0.0,
            prwb: 0.0,
            cj: 1e-3,
            pb: 0.8,
            cjsw: 1e-10,
            mjsw: 0.5,
            cjswg: 2e-10,
            mjswg: 0.5,
            pvth0: 0.0,
            prdsw: 0.0,
            pk2: 0.0,
            pk2s: 1e-3,
            wint: 0.0,
            lint: 0.0,
            dll: 0.0,
            dlc: 0.0,
            dwc: 0.0,
            dwg: 0.0,
            binunit: 1.0,
            binned_length: Vec::new(),
            binned_width: Vec::new(),
            level: 3,
        }
    }
}

#[derive(Debug, Clone)]
pub struct BSIM3 {
    pub name: String,
    pub node_d: usize,
    pub node_g: usize,
    pub node_s: usize,
    pub node_b: usize,
    pub model: BSIM3Model,
    pub width: f64,
    pub length: f64,
    pub number_series: i32,
}

impl BSIM3 {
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
            model: BSIM3Model::default(),
            width: 1e-5,
            length: 1e-6,
            number_series: 1,
        }
    }

    pub fn compute_params(&self, _vgb: f64, _vdb: f64, vsb: f64) -> BSIM3Params {
        let m = &self.model;
        let _w = self.width;
        let _l = self.length;
        let t = FNOM;

        let epsrox = 3.9;
        let epssi = 11.7;
        let qe = 1.6e-19;
        let k = 1.38e-23;

        let cox = epsrox * epssi / (m.tox * 1e2) * 1e4 / qe;
        let beta0 = m.u0 * cox * 1e-4;
        let vth0 = m.vth0;
        let phi = 2.0 * (k * t / qe) * (self.nch() / 1e6).ln();
        let sqrt_phi = phi.sqrt();
        let phis = sqrt_phi * sqrt_phi;

        let vfb = m.vfb;
        let vth = vth0 + m.pvth0;

        let _n = m.nfactor;
        let ngate = self.nch();

        let qb0 = if vsb > 0.0 {
            let arg = vsb + phi;
            if arg < 0.0 {
                0.0
            } else {
                (arg * phi.sqrt() - vsb - 0.5 * phis).sqrt()
            }
        } else {
            let arg = phi - vsb;
            if arg < 0.0 {
                0.0
            } else {
                (arg * arg - 0.5 * phis).sqrt()
            }
        };

        let vdd = m.vdd;
        let cdsc = m.cdsc;
        let cdscb = m.cdscb;

        let dvth0 = cdsc * (vdd - 1.0) / (cox + cdscb.max(1e-20));
        let vthn = vth + dvth0 - m.pvth0;

        let vsat = m.vsat;
        let ua = m.ua;
        let ub = m.ub;
        let uc = m.uc;

        let pclm = m.pclm;
        let pdibl1 = m.pdibl1;
        let pdibl2 = m.pdibl2;
        let rdsw = m.rdsw;

        let drout = m.drout;

        BSIM3Params {
            vth: vthn,
            vfb,
            beta0,
            phi,
            ngate,
            qb0,
            vsat,
            ua,
            ub,
            uc,
            pclm,
            pdibl1,
            pdibl2,
            rdsw,
            drout,
            cox,
        }
    }

    pub fn nch(&self) -> f64 {
        self.model.nch
    }

    #[allow(
        clippy::manual_clamp,
        reason = "Preserve the model's lower bound for NaN inputs. clamp would propagate NaN."
    )]
    pub fn ids(&self, vgs: f64, vds: f64, vbs: f64, vbd: f64) -> (f64, f64, f64) {
        let m = &self.model;
        let w = self.width;
        let l = self.length;
        let _t = FNOM;

        let epsrox = 3.9;
        let epssi = 11.7;
        let qe = 1.6e-19;

        let cox = epsrox * epssi / (m.tox * 1e2) * 1e4 / qe;

        let vgb = vgs - vbs;
        let vdb = vds + vbs;
        let vsb = vbs;

        let params = self.compute_params(vgb, vdb, vsb);
        let vth = params.vth;
        let _vfb = params.vfb;
        let beta0 = params.beta0;
        let ua = params.ua;
        let ub = params.ub;
        let uc = params.uc;
        let vsat = params.vsat;
        let pclm = params.pclm;
        let rdsw = params.rdsw;
        let drout = params.drout;
        let pdibl1 = params.pdibl1;
        let pdibl2 = params.pdibl2;

        let vgs_eff = vgs.max(0.0);
        let vds_eff = vds.max(0.0);
        let vbs_eff = (-vsb).max(0.0).min(0.5);
        let vbd_eff = (-vbd).max(0.0).min(0.5);

        let phi = params.phi;
        let _sqrt_phis = (phi - vbs_eff).sqrt();
        let _qb0 = params.qb0;

        let vth_sc = vth - 0.5 * (vbs_eff + vbd_eff) * (m.cdscb / (cox + m.cdscb.max(1e-20)));
        let vth_final = vth_sc + m.pvth0;

        let (ids, gm, gds) = if vgs_eff < vth_final || vds_eff == 0.0 {
            (0.0, 0.0, 0.0)
        } else {
            let vgsteff = vgs_eff - vth_final;

            let ueff = ua + ub / (vgsteff + 1e-3).max(1e-3) + uc * vbs_eff;
            let u0 = m.u0 * (1.0 + ueff / m.u0).max(0.5).min(2.0);

            let beta = beta0 * w / l * u0;

            let esat = 2.0 * vsat / u0;
            let _litl = 0.25e-7;
            let lambda = pclm / esat.max(1e6) * vds_eff / l.max(1e-7);

            let vdseff = if vds_eff < vgsteff * (1.0 - lambda.max(1e-10)) {
                vds_eff
            } else {
                vgsteff * (1.0 - lambda)
            }
            .max(0.0);

            let ids_lin =
                beta * vdseff * (vgs_eff - vth_final - 0.5 * vdseff) * (1.0 + pdibl1 * vbd_eff);

            let gds_lin = beta * (vgs_eff - vth_final - vdseff) * (1.0 + pdibl2 * vbd_eff);

            let pclmg = m.pclmg;
            let lambda2 = if vdseff > 0.9 * vds_eff {
                pclmg / esat.max(1e6) * vds_eff / l.max(1e-7)
            } else {
                0.0
            };

            let vdsat = if vdseff > 0.9 * vds_eff {
                (vgs_eff - vth_final) / (1.0 + lambda2.max(1e-10))
            } else {
                vdseff
            };

            let alpha0 = if vdsat > 0.0 {
                1.0 / (1.0 + drout * vdsat / l.max(1e-7))
            } else {
                1.0
            };

            let ids_sat = beta * vdsat * (vgs_eff - vth_final - 0.5 * vdsat) * alpha0;

            let ids = if vdseff < vds_eff {
                ids_lin * vdseff / vds_eff.max(1e-6)
            } else {
                ids_sat
            };

            let gm = if vdseff < vds_eff {
                beta * vdseff * (1.0 - lambda).max(0.1)
            } else {
                beta * vdsat * alpha0 * (1.0 - 0.5 * vdsat / (vgs_eff - vth_final + 1e-6))
            };

            let gds = if vdseff < vds_eff {
                gds_lin * vdseff / vds_eff.max(1e-6)
            } else {
                ids_sat * drout / l.max(1e-7) * alpha0
            };

            let rds = if rdsw > 0.0 { rdsw / w.max(1e-6) } else { 0.0 };
            let ids_rds = if rds > 0.0 {
                ids / (1.0 + rds * gm)
            } else {
                ids
            };
            let gm_rds = if rds > 0.0 { gm / (1.0 + rds * gm) } else { gm };
            let gds_rds = if rds > 0.0 {
                gds / (1.0 + rds * gm)
            } else {
                gds
            };

            (ids_rds, gm_rds, gds_rds)
        };

        (ids, gm, gds)
    }
}

#[derive(Debug, Clone)]
pub struct BSIM3Params {
    pub vth: f64,
    pub vfb: f64,
    pub beta0: f64,
    pub phi: f64,
    pub ngate: f64,
    pub qb0: f64,
    pub vsat: f64,
    pub ua: f64,
    pub ub: f64,
    pub uc: f64,
    pub pclm: f64,
    pub pdibl1: f64,
    pub pdibl2: f64,
    pub rdsw: f64,
    pub drout: f64,
    pub cox: f64,
}

impl BSIM3 {
    pub fn cgso(&self) -> f64 {
        let epssi = 11.7;
        let m = &self.model;
        0.5 * epssi * 1e-12 / m.tox.max(1e-10) * self.width
    }

    pub fn cgdo(&self) -> f64 {
        self.cgso()
    }

    pub fn cgbo(&self) -> f64 {
        let epssi = 11.7;
        let m = &self.model;
        2.0 * epssi * 1e-12 * (m.dll + m.dlc) / 1.0
    }
}

impl Element for BSIM3 {
    fn element_type(&self) -> ElementType {
        ElementType::BSIM3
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
        let vbs = 0.0;
        let vbd = 0.0;
        let (ids, gm, gds) = self.ids(vgs, vds, vbs, vbd);
        let gd = gm + gds;

        let rds = if self.model.rdsw > 0.0 {
            self.model.rdsw / self.width.max(1e-6)
        } else {
            0.0
        };
        let rd = if rds > 0.0 { rds / 2.0 } else { 0.0 };
        let rs = rd;

        let gds_eff = if rds > 0.0 { 1.0 / rds } else { gd };

        if self.node_d > 0 && self.node_d <= n {
            let idx_d = self.node_d - 1;
            eq.add_matrix(idx_d, idx_d, gd + 1.0 / rd.max(1e-9));
        }
        if self.node_s > 0 && self.node_s <= n {
            let idx_s = self.node_s - 1;
            eq.add_matrix(idx_s, idx_s, gd + 1.0 / rs.max(1e-9));
        }
        if self.node_d > 0 && self.node_s > 0 && self.node_d <= n && self.node_s <= n {
            let idx_d = self.node_d - 1;
            let idx_s = self.node_s - 1;
            eq.add_matrix(idx_d, idx_s, -(gds_eff));
            eq.add_matrix(idx_s, idx_d, -(gds_eff));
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
        let vbs = 0.0;
        let vbd = 0.0;
        let (_, gm, gds) = self.ids(vgs, vds, vbs, vbd);

        let cgso = self.cgso();
        let cgdo = self.cgdo();
        let cgb = self.cgbo();

        let gd = gm + gds;
        let cgd = cgdo;
        let cgs = cgso;

        let yd = Complex64::new(gd, omega * cgd);
        let ys = Complex64::new(gd, omega * cgs);
        let yg = Complex64::new(0.0, omega * cgb);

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
        _state: &ElementState,
    ) {
        let mos_state = MosfetState::zero();
        self.stamp_transient_with_state(eq, dt, mos_state);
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
        self.stamp_transient_with_state(eq, dt, mos_state);
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl BSIM3 {
    fn stamp_transient_with_state(
        &self,
        eq: &mut crate::stamping::EquationSystem,
        dt: f64,
        mos_state: MosfetState,
    ) {
        let n = eq.num_nodes;
        let (ids, gm, gds) = self.ids(mos_state.vgs, mos_state.vds, mos_state.vbs, 0.0);
        let gd = gm + gds;

        let cgso = self.cgso();
        let cgdo = self.cgdo();
        let g_eq = (cgso + cgdo) / dt;

        if self.node_d > 0 && self.node_d <= n {
            let idx_d = self.node_d - 1;
            eq.add_matrix(idx_d, idx_d, gd + g_eq);
        }
        if self.node_s > 0 && self.node_s <= n {
            let idx_s = self.node_s - 1;
            eq.add_matrix(idx_s, idx_s, gd + g_eq);
        }
        if self.node_d > 0 && self.node_s > 0 && self.node_d <= n && self.node_s <= n {
            let idx_d = self.node_d - 1;
            let idx_s = self.node_s - 1;
            eq.add_matrix(idx_d, idx_s, -(gd));
            eq.add_matrix(idx_s, idx_d, -(gd));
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
}
