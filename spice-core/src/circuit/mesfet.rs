#[derive(Debug, Clone)]
pub struct TOM1Params {
    pub vto: f64,
    pub beta: f64,
    pub lambda_: f64,
    pub alpha: f64,
    pub rs: f64,
    pub rd: f64,
    pub rg: f64,
    pub cgs: f64,
    pub cgd: f64,
    pub cds: f64,
    pub tau: f64,
    pub is: f64,
    pub n: f64,
}

impl TOM1Params {
    #[allow(
        clippy::too_many_arguments,
        reason = "Keep the public TOM1 parameter order."
    )]
    pub fn new(
        vto: f64,
        beta: f64,
        lambda_: f64,
        alpha: f64,
        rs: f64,
        rd: f64,
        rg: f64,
        cgs: f64,
        cgd: f64,
        cds: f64,
        tau: f64,
        is_: f64,
        n: f64,
    ) -> Self {
        Self {
            vto,
            beta,
            lambda_,
            alpha,
            rs,
            rd,
            rg,
            cgs,
            cgd,
            cds,
            tau,
            is: is_,
            n,
        }
    }
}

pub struct MESFET {
    pub name: String,
    pub drain_node: usize,
    pub gate_node: usize,
    pub source_node: usize,
    pub bulk_node: usize,
    pub width: f64,
    pub length: f64,
    pub model: TOM1Params,
}

impl MESFET {
    #[allow(
        clippy::too_many_arguments,
        reason = "Keep the public four-terminal MESFET constructor signature."
    )]
    pub fn new(
        name: impl Into<String>,
        drain_node: usize,
        gate_node: usize,
        source_node: usize,
        bulk_node: usize,
        width: f64,
        length: f64,
        model: TOM1Params,
    ) -> Self {
        Self {
            name: name.into(),
            drain_node,
            gate_node,
            source_node,
            bulk_node,
            width,
            length,
            model,
        }
    }

    pub fn ids(&self, vgs: f64, vds: f64) -> f64 {
        let vto = self.model.vto;
        let beta = self.model.beta * (self.width / self.length);
        let lambda_ = self.model.lambda_;
        let alpha = self.model.alpha;

        if vgs <= vto {
            return 0.0;
        }

        let vgs_eff = (vgs - vto).max(0.0);
        let id_sat = beta * vgs_eff.powi(2) * (1.0 + lambda_ * vds);

        let alpha_vds = alpha * vds;
        if alpha_vds > 10.0 {
            return id_sat;
        }

        let sat_factor = (1.0 + alpha_vds).sqrt() - alpha_vds * 0.5;
        id_sat * sat_factor.max(0.1)
    }

    pub fn gm(&self, vgs: f64, vds: f64) -> f64 {
        let vto = self.model.vto;
        let beta = self.model.beta * (self.width / self.length);
        let lambda_ = self.model.lambda_;
        let alpha = self.model.alpha;

        if vgs <= vto {
            return 0.0;
        }

        let vgs_eff = (vgs - vto).max(0.0);
        let gm_sat = 2.0 * beta * vgs_eff * (1.0 + lambda_ * vds);

        let alpha_vds = alpha * vds;
        let sat_deriv = if alpha_vds > 10.0 {
            0.0
        } else {
            0.5 * alpha / (1.0 + alpha_vds).sqrt()
        };

        gm_sat * (1.0 - sat_deriv * vds).max(0.1)
    }

    pub fn gds(&self, vgs: f64, vds: f64) -> f64 {
        let vto = self.model.vto;
        let beta = self.model.beta * (self.width / self.length);
        let lambda_ = self.model.lambda_;
        let alpha = self.model.alpha;

        if vgs <= vto {
            return 0.0;
        }

        let vgs_eff = (vgs - vto).max(0.0);
        let gds_sat = beta * vgs_eff.powi(2) * lambda_;

        let alpha_vds = alpha * vds;
        let sat_deriv = if alpha_vds > 10.0 {
            0.0
        } else {
            0.5 * alpha / (1.0 + alpha_vds).sqrt()
        };

        gds_sat * (1.0 - sat_deriv * vds).max(0.1)
    }

    pub fn cgso(&self) -> f64 {
        self.model.cgs * self.width
    }

    pub fn cgdo(&self) -> f64 {
        self.model.cgd * self.width
    }

    pub fn cdso(&self) -> f64 {
        self.model.cds * self.width
    }

    pub fn stamp_dc(
        &self,
        conductance: &mut nalgebra::DMatrix<f64>,
        _rhs: &mut nalgebra::DVector<f64>,
        num_nodes: usize,
        vgs: f64,
        vds: f64,
    ) {
        let _ids = self.ids(vgs, vds);
        let gm = self.gm(vgs, vds);
        let gds = self.gds(vgs, vds);

        let gd = 1.0 / (self.model.rd + self.model.rs + 1e-10);

        if self.drain_node < num_nodes && self.source_node < num_nodes {
            let d_idx = if self.drain_node == 0 {
                0
            } else {
                self.drain_node - 1
            };
            let s_idx = if self.source_node == 0 {
                0
            } else {
                self.source_node - 1
            };
            let g_idx = if self.gate_node == 0 {
                0
            } else {
                self.gate_node - 1
            };

            conductance[(d_idx, d_idx)] += gds + gd;
            conductance[(d_idx, s_idx)] -= gd;
            conductance[(s_idx, d_idx)] -= gd + gm;
            conductance[(s_idx, s_idx)] += gd + gm + gd;
            conductance[(d_idx, g_idx)] -= gm;
            conductance[(s_idx, g_idx)] += gm;
        }
    }
}

pub struct TOM2Params {
    pub vto: f64,
    pub beta: f64,
    pub lambda_: f64,
    pub alpha: f64,
    pub beta2: f64,
    pub alpha2: f64,
    pub rs: f64,
    pub rd: f64,
    pub rg: f64,
    pub cgs: f64,
    pub cgd: f64,
    pub cds: f64,
    pub gamma: f64,
    pub chi: f64,
}

impl TOM2Params {
    pub fn new() -> Self {
        Self {
            vto: -0.5,
            beta: 1e-4,
            lambda_: 0.0,
            alpha: 1.0,
            beta2: 1e-5,
            alpha2: 2.0,
            rs: 0.0,
            rd: 0.0,
            rg: 0.0,
            cgs: 0.0,
            cgd: 0.0,
            cds: 0.0,
            gamma: 0.0,
            chi: 0.0,
        }
    }
}

impl Default for TOM2Params {
    fn default() -> Self {
        Self::new()
    }
}

pub struct MESFET2 {
    pub name: String,
    pub drain_node: usize,
    pub gate_node: usize,
    pub source_node: usize,
    pub bulk_node: usize,
    pub width: f64,
    pub length: f64,
    pub model: TOM2Params,
}

impl MESFET2 {
    #[allow(
        clippy::too_many_arguments,
        reason = "Keep the public four-terminal MESFET constructor signature."
    )]
    pub fn new(
        name: impl Into<String>,
        drain_node: usize,
        gate_node: usize,
        source_node: usize,
        bulk_node: usize,
        width: f64,
        length: f64,
        model: TOM2Params,
    ) -> Self {
        Self {
            name: name.into(),
            drain_node,
            gate_node,
            source_node,
            bulk_node,
            width,
            length,
            model,
        }
    }

    pub fn ids(&self, vgs: f64, vds: f64) -> f64 {
        let vto = self.model.vto;
        let beta = self.model.beta * (self.width / self.length);
        let lambda_ = self.model.lambda_;
        let alpha = self.model.alpha;
        let beta2 = self.model.beta2 * (self.width / self.length);
        let _alpha2 = self.model.alpha2;

        if vgs <= vto {
            return 0.0;
        }

        let vgs_eff = (vgs - vto - self.model.chi * vds).max(0.0);

        let id1 = beta * vgs_eff.powi(2) * (1.0 + lambda_ * vds);
        let id2 = beta2 * vgs_eff.powi(3) * vds;

        let alpha_vds = alpha * vds;
        let sat_factor = if alpha_vds > 10.0 {
            1.0
        } else {
            (1.0 + alpha_vds).sqrt() - alpha_vds * 0.5
        };

        (id1 + id2) * sat_factor.max(0.1)
    }
}

pub struct TOM3Params {
    pub vto: f64,
    pub beta: f64,
    pub lambda_: f64,
    pub alpha: f64,
    pub rs: f64,
    pub rd: f64,
    pub rg: f64,
    pub cgs: f64,
    pub cgd: f64,
    pub cds: f64,
    pub gamma: f64,
    pub phi: f64,
    pub delta: f64,
}

impl TOM3Params {
    pub fn new() -> Self {
        Self {
            vto: -0.5,
            beta: 1e-4,
            lambda_: 0.0,
            alpha: 1.0,
            rs: 0.0,
            rd: 0.0,
            rg: 0.0,
            cgs: 0.0,
            cgd: 0.0,
            cds: 0.0,
            gamma: 0.0,
            phi: 0.3,
            delta: 0.1,
        }
    }
}

impl Default for TOM3Params {
    fn default() -> Self {
        Self::new()
    }
}

pub struct MESFET3 {
    pub name: String,
    pub drain_node: usize,
    pub gate_node: usize,
    pub source_node: usize,
    pub bulk_node: usize,
    pub width: f64,
    pub length: f64,
    pub model: TOM3Params,
}

impl MESFET3 {
    #[allow(
        clippy::too_many_arguments,
        reason = "Keep the public four-terminal MESFET constructor signature."
    )]
    pub fn new(
        name: impl Into<String>,
        drain_node: usize,
        gate_node: usize,
        source_node: usize,
        bulk_node: usize,
        width: f64,
        length: f64,
        model: TOM3Params,
    ) -> Self {
        Self {
            name: name.into(),
            drain_node,
            gate_node,
            source_node,
            bulk_node,
            width,
            length,
            model,
        }
    }

    pub fn ids(&self, vgs: f64, vds: f64) -> f64 {
        let vto = self.model.vto;
        let beta = self.model.beta * (self.width / self.length);
        let lambda_ = self.model.lambda_;
        let alpha = self.model.alpha;

        if vgs <= vto {
            return 0.0;
        }

        let vgs_eff = (vgs - vto - self.model.gamma * vds).max(0.0);

        let poly_term = 1.0 + self.model.phi * vgs_eff + self.model.delta * vgs_eff.powi(2);

        let id = beta * vgs_eff.powi(2) * (1.0 + lambda_ * vds) * poly_term;

        let alpha_vds = alpha * vds;
        let sat_factor = if alpha_vds > 10.0 {
            1.0
        } else {
            (1.0 + alpha_vds).sqrt() - alpha_vds * 0.5
        };

        id * sat_factor.max(0.1)
    }
}

pub fn parse_mesfet(line: &str) -> Option<MESFETParseResult> {
    let parts: Vec<&str> = line.split_whitespace().collect();

    if parts.is_empty() || !parts[0].starts_with('Z') || parts[0].len() < 2 {
        return None;
    }

    let name = parts[0].to_string();
    let drain = parts.get(1).and_then(|s| s.parse().ok()).unwrap_or(0);
    let gate = parts.get(2).and_then(|s| s.parse().ok()).unwrap_or(0);
    let source = parts.get(3).and_then(|s| s.parse().ok()).unwrap_or(0);
    let bulk = parts.get(4).and_then(|s| s.parse().ok()).unwrap_or(0);
    let model_name = parts.get(5).map(|s| s.to_string()).unwrap_or_default();

    let width = parts
        .get(6)
        .and_then(|s| s.trim_start_matches("W=").parse().ok())
        .unwrap_or(100e-6);
    let length = parts
        .get(7)
        .and_then(|s| s.trim_start_matches("L=").parse().ok())
        .unwrap_or(1e-6);

    Some(MESFETParseResult {
        name,
        drain_node: drain,
        gate_node: gate,
        source_node: source,
        bulk_node: bulk,
        model_name,
        width,
        length,
    })
}

pub struct MESFETParseResult {
    pub name: String,
    pub drain_node: usize,
    pub gate_node: usize,
    pub source_node: usize,
    pub bulk_node: usize,
    pub model_name: String,
    pub width: f64,
    pub length: f64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_tom1_ids() {
        let model = TOM1Params::new(
            -0.5, 1e-4, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1e-14, 1.0,
        );
        let mesfet = MESFET::new("M1", 1, 2, 0, 0, 100e-6, 1e-6, model);

        let ids_off = mesfet.ids(-1.0, 5.0);
        assert!(ids_off == 0.0, "Device should be off when Vgs < Vt");

        let ids_on = mesfet.ids(0.0, 5.0);
        assert!(ids_on > 0.0, "Device should be on when Vgs > Vt");
    }

    #[test]
    fn test_tom2_ids() {
        let model = TOM2Params::new();
        let vto = model.vto;
        let mesfet = MESFET2::new("M1", 1, 2, 0, 0, 100e-6, 1e-6, model);

        let ids_off = mesfet.ids(vto - 0.1, 5.0);
        assert!(ids_off == 0.0, "Device should be off when Vgs < Vt");

        let ids_on = mesfet.ids(0.0, 5.0);
        assert!(ids_on > 0.0, "Device should be on when Vgs > Vt");
    }

    #[test]
    fn test_tom3_ids() {
        let model = TOM3Params::new();
        let vto = model.vto;
        let mesfet = MESFET3::new("M1", 1, 2, 0, 0, 100e-6, 1e-6, model);

        let ids_off = mesfet.ids(vto - 0.1, 5.0);
        assert!(ids_off == 0.0, "Device should be off when Vgs < Vt");

        let ids_on = mesfet.ids(0.0, 5.0);
        assert!(ids_on > 0.0, "Device should be on when Vgs > Vt");
    }
}
