use super::*;
use num_complex::Complex64;
use std::any::Any;

pub struct BJT {
    pub name: String,
    pub node_c: usize,
    pub node_b: usize,
    pub node_e: usize,
    pub node_sub: usize,
    pub model: BJTModel,
}

#[derive(Debug, Clone)]
pub struct BJTModel {
    pub polarity: BJTPolarity,
    pub is: f64,
    pub bf: f64,
    pub br: f64,
    pub vje: f64,
    pub vjc: f64,
    pub cje: f64,
    pub cjc: f64,
    pub tf: f64,
    pub tr: f64,
    pub vaf: f64,
    pub var: f64,
    pub tnom: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BJTPolarity {
    Npn,
    Pnp,
}

impl Default for BJTModel {
    fn default() -> Self {
        Self {
            polarity: BJTPolarity::Npn,
            is: 1e-15,
            bf: 100.0,
            br: 1.0,
            vje: 0.75,
            vjc: 0.75,
            cje: 0.5e-12,
            cjc: 0.5e-12,
            tf: 0.1e-9,
            tr: 5.0e-9,
            vaf: 100.0,
            var: 10.0,
            tnom: 27.0,
        }
    }
}

impl BJT {
    pub fn new(
        name: impl Into<String>,
        node_c: usize,
        node_b: usize,
        node_e: usize,
        node_sub: usize,
    ) -> Self {
        Self {
            name: name.into(),
            node_c,
            node_b,
            node_e,
            node_sub,
            model: BJTModel::default(),
        }
    }

    pub fn ebers_moll(&self, vbe: f64, vbc: f64) -> (f64, f64, f64, f64, f64) {
        let vt = VT;
        let is = self.model.is;
        let alpha_f = self.model.bf / (self.model.bf + 1.0);
        let alpha_r = self.model.br / (self.model.br + 1.0);

        let exp_bevt = if vbe > -10.0 * vt {
            (vbe / vt).exp()
        } else {
            0.0
        };
        let exp_bcvt = if vbc > -10.0 * vt {
            (vbc / vt).exp()
        } else {
            0.0
        };

        let ie = is * (exp_bevt - 1.0) - alpha_r * is * (exp_bcvt - 1.0);
        let ic = alpha_f * is * (exp_bevt - 1.0) - is * (exp_bcvt - 1.0);
        let ib = -ie - ic;

        let gm = is * exp_bevt / vt;
        let gmu = is * exp_bcvt / vt;

        (ie, ic, ib, gm, gmu)
    }

    fn junction_terms(&self, voltage: f64, scale: f64) -> (f64, f64) {
        let vt = VT;
        let exponent = (voltage.clamp(-5.0, 1.0) / vt).clamp(-80.0, 80.0);
        let exp_v = exponent.exp();
        let current = scale * (exp_v - 1.0);
        let conductance = scale * exp_v / vt;
        (current, conductance)
    }

    fn polarity_factor(&self) -> f64 {
        match self.model.polarity {
            BJTPolarity::Npn => 1.0,
            BJTPolarity::Pnp => -1.0,
        }
    }

    fn default_vbe(&self) -> f64 {
        0.7 * self.polarity_factor()
    }

    fn small_signal_jacobian(&self, vbe: f64, vbc: f64) -> [[f64; 3]; 3] {
        let polarity = self.polarity_factor();
        let vbe = polarity * vbe;
        let vbc = polarity * vbc;
        let is = self.model.is.abs().max(1e-30);
        let bf = self.model.bf.abs().max(1e-12);
        let br = self.model.br.abs().max(1e-12);

        let (_, gbe) = self.junction_terms(vbe, is / bf);
        let (_, gbc) = self.junction_terms(vbc, is / br);
        let (_, gm_f) = self.junction_terms(vbe, is);
        let (_, gm_r) = self.junction_terms(vbc, is);

        [
            [gm_r + gbc, gm_f - gm_r - gbc, -gm_f],
            [-gbc, gbe + gbc, -gbe],
            [-gm_r, -gm_f - gbe + gm_r, gm_f + gbe],
        ]
    }

    pub fn terminal_currents(&self, vbe: f64, vbc: f64) -> (f64, f64, f64) {
        let polarity = self.polarity_factor();
        let vbe = polarity * vbe;
        let vbc = polarity * vbc;
        let is = self.model.is.abs().max(1e-30);
        let bf = self.model.bf.abs().max(1e-12);
        let br = self.model.br.abs().max(1e-12);
        let (ibe, _) = self.junction_terms(vbe, is / bf);
        let (ibc, _) = self.junction_terms(vbc, is / br);
        let (ixf, _) = self.junction_terms(vbe, is);
        let (ixr, _) = self.junction_terms(vbc, is);

        let ic = polarity * (ixf - ixr - ibc);
        let ib = polarity * (ibe + ibc);
        let ie = polarity * (-ixf - ibe + ixr);
        (ic, ib, ie)
    }

    fn stamp_linearized(&self, eq: &mut crate::stamping::EquationSystem, vbe: f64, vbc: f64) {
        let n = eq.num_nodes;
        let (ic, ib, ie) = self.terminal_currents(vbe, vbc);
        let currents = [ic, ib, ie];
        let jacobian = self.small_signal_jacobian(vbe, vbc);
        let nodes = [self.node_c, self.node_b, self.node_e];

        let vb0 = vbe;
        let vc0 = vbe - vbc;
        let ve0 = 0.0;
        let voltages = [vc0, vb0, ve0];

        for (row_pos, &row_node) in nodes.iter().enumerate() {
            if row_node == 0 || row_node > n {
                continue;
            }

            let row = row_node - 1;
            for (col_pos, &col_node) in nodes.iter().enumerate() {
                if col_node > 0 && col_node <= n {
                    eq.add_matrix(row, col_node - 1, jacobian[row_pos][col_pos]);
                }
            }

            let linear_current = jacobian[row_pos]
                .iter()
                .zip(voltages.iter())
                .map(|(g, v)| g * v)
                .sum::<f64>();
            let i_eq = currents[row_pos] - linear_current;
            eq.add_rhs(row, -i_eq);
        }
    }

    fn stamp_small_signal(
        &self,
        eq: &mut crate::stamping::ComplexEquationSystem,
        vbe: f64,
        vbc: f64,
        omega: f64,
    ) {
        let n = eq.num_nodes;
        let mut jacobian = self
            .small_signal_jacobian(vbe, vbc)
            .map(|row| row.map(|value| Complex64::new(value, 0.0)));

        let ybe = Complex64::new(0.0, omega * (self.model.cje + self.model.tf.max(0.0) * 0.0));
        let ybc = Complex64::new(0.0, omega * self.model.cjc);
        jacobian[1][1] += ybe + ybc;
        jacobian[1][2] -= ybe;
        jacobian[2][1] -= ybe;
        jacobian[2][2] += ybe;
        jacobian[1][0] -= ybc;
        jacobian[0][1] -= ybc;
        jacobian[0][0] += ybc;

        let nodes = [self.node_c, self.node_b, self.node_e];
        for (row_pos, &row_node) in nodes.iter().enumerate() {
            if row_node == 0 || row_node > n {
                continue;
            }

            let row = row_node - 1;
            for (col_pos, &col_node) in nodes.iter().enumerate() {
                if col_node > 0 && col_node <= n {
                    eq.add_matrix(row, col_node - 1, jacobian[row_pos][col_pos]);
                }
            }
        }
    }
}

impl Element for BJT {
    fn element_type(&self) -> ElementType {
        ElementType::BJT
    }

    fn get_nodes(&self) -> Vec<usize> {
        vec![self.node_c, self.node_b, self.node_e, self.node_sub]
    }

    fn get_name(&self) -> &str {
        &self.name
    }

    fn stamp_dc(&self, eq: &mut crate::stamping::EquationSystem) {
        self.stamp_linearized(eq, self.default_vbe(), 0.0);
    }

    fn stamp_operating_point(
        &self,
        eq: &mut crate::stamping::EquationSystem,
        state: &ElementState,
        element_id: usize,
    ) {
        let bjt_state = state
            .bjt_state(element_id)
            .cloned()
            .unwrap_or_else(|| BJTState::default_with_vbe(self.default_vbe()));
        self.stamp_linearized(eq, bjt_state.vbe, bjt_state.vbc);
    }

    fn stamp_ac(&self, eq: &mut crate::stamping::ComplexEquationSystem, omega: f64) {
        self.stamp_small_signal(eq, self.default_vbe(), 0.0, omega);
    }

    fn stamp_ac_operating_point(
        &self,
        eq: &mut crate::stamping::ComplexEquationSystem,
        omega: f64,
        state: &ElementState,
        element_id: usize,
    ) {
        let bjt_state = state
            .bjt_state(element_id)
            .cloned()
            .unwrap_or_else(|| BJTState::default_with_vbe(self.default_vbe()));
        self.stamp_small_signal(eq, bjt_state.vbe, bjt_state.vbc, omega);
    }

    fn stamp_transient(
        &self,
        eq: &mut crate::stamping::EquationSystem,
        dt: f64,
        state: &ElementState,
    ) {
        let _ = dt;
        let vc = state
            .node_voltages
            .get(&self.node_c)
            .copied()
            .unwrap_or(0.0);
        let vb = state
            .node_voltages
            .get(&self.node_b)
            .copied()
            .unwrap_or(self.default_vbe());
        let ve = state
            .node_voltages
            .get(&self.node_e)
            .copied()
            .unwrap_or(0.0);
        self.stamp_linearized(eq, vb - ve, vb - vc);
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}
