mod early;
use early::EarlyEffect;

use super::depletion::JunctionCapacitance;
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
    /// Grading coefficients for base-emitter and base-collector junctions.
    pub mje: f64,
    pub mjc: f64,
    /// Forward-bias fraction for the linear capacitance continuation.
    pub fc: f64,
    /// Zero-bias base-emitter depletion capacitance in farads.
    pub cje: f64,
    /// Zero-bias base-collector depletion capacitance in farads.
    pub cjc: f64,
    /// Forward transit time in seconds, applied to the BE transport current.
    pub tf: f64,
    /// Reverse transit time in seconds, applied to the BC transport current.
    pub tr: f64,
    /// Forward Early voltage in volts. Zero disables collector modulation.
    pub vaf: f64,
    /// Reverse Early voltage in volts. Zero disables emitter modulation.
    pub var: f64,
    /// Nominal temperature of IS, BF and BR in degrees Celsius.
    pub tnom: f64,
    /// Activation energy in eV.
    pub eg: f64,
    /// Temperature exponent of IS.
    pub xti: f64,
    /// Temperature exponent of BF and BR.
    pub xtb: f64,
    /// Operating temperature in degrees Celsius, local to this instance.
    pub temperature_c: f64,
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
            mje: 0.33,
            mjc: 0.33,
            fc: 0.5,
            cje: 0.0,
            cjc: 0.0,
            tf: 0.0,
            tr: 0.0,
            vaf: 0.0,
            var: 0.0,
            tnom: 27.0,
            eg: 1.11,
            xti: 3.0,
            xtb: 0.0,
            temperature_c: 27.0,
        }
    }
}

struct JunctionParameters {
    vt: f64,
    is: f64,
    bf: f64,
    br: f64,
}

/// Transport charge in one physical junction of the Ebers–Moll model.
/// The transit time multiplies the transport current, not the base current.
#[derive(Clone, Copy)]
pub(super) struct DiffusionCharge {
    time: f64,
    is: f64,
    vt: f64,
    early: EarlyEffect,
    pub(super) collector: usize,
}

impl DiffusionCharge {
    // Only the BE branch can depend on the opposite (BC) voltage. Its
    // displacement current flows from base to emitter, never to collector.
    pub(super) fn linearize(self, voltage: f64, vbc: f64, polarity: f64) -> (f64, f64, f64) {
        let normalized = polarity * voltage;
        let (current, g) = BJT::junction_terms(normalized, self.is, self.vt);
        let q = polarity * self.time * current;
        let d = self.early.forward(normalized);
        let factor = d.factor(voltage, vbc);
        (
            q * factor,
            (self.time * g).mul_add(factor, q * d.be),
            q * d.bc,
        )
    }
}

impl BJTModel {
    /// Scale from the nominal parameters on every evaluation. The same
    /// temperature law drives the terminal currents and their Jacobian.
    fn junction_parameters(&self) -> JunctionParameters {
        let kelvin = self.temperature_c + 273.15;
        let nominal = self.tnom + 273.15;
        let vt = VT * (kelvin / 300.15);
        if self.temperature_c == self.tnom {
            return JunctionParameters {
                vt,
                is: self.is,
                bf: self.bf,
                br: self.br,
            };
        }
        let vt_nom = VT * (nominal / 300.15);
        let ratio = kelvin / nominal;
        let is_scale = (self.xti * ratio.ln() + self.eg * (vt_nom.recip() - vt.recip())).exp();
        let beta_scale = ratio.powf(self.xtb);
        JunctionParameters {
            vt,
            is: self.is * is_scale,
            bf: self.bf * beta_scale,
            br: self.br * beta_scale,
        }
    }

    fn depletion_capacitances(&self, polarity: f64) -> [JunctionCapacitance; 2] {
        let make = |zero_bias, potential, grading| {
            JunctionCapacitance {
                zero_bias,
                potential,
                grading,
                fc: self.fc,
                polarity,
            }
            .at_temperature(self.tnom, self.temperature_c)
        };
        [
            make(self.cje, self.vje, self.mje),
            make(self.cjc, self.vjc, self.mjc),
        ]
    }

    pub(crate) fn valid_temperature_model(&self) -> bool {
        let JunctionParameters { vt, is, bf, br } = self.junction_parameters();
        self.tnom.is_finite()
            && self.tnom > -273.15
            && self.eg.is_finite()
            && self.eg >= 0.0
            && self.xti.is_finite()
            && self.xtb.is_finite()
            && [self.vaf, self.var]
                .into_iter()
                .all(|v| v.is_finite() && (v == 0.0 || v.recip().is_finite()))
            && [self.tf, self.tr]
                .into_iter()
                .all(|time| time.is_finite() && time >= 0.0)
            && [self.vje, self.vjc]
                .into_iter()
                .all(|v| v.is_finite() && v > 0.0)
            && self
                .depletion_capacitances(1.0)
                .iter()
                .all(JunctionCapacitance::valid)
            && [vt, is, bf, br, is / bf, is / br]
                .into_iter()
                .all(|value| value.is_finite() && value > 0.0)
    }
}

impl BJT {
    /// Signed terminal voltages Vb - Ve and Vb - Vc apply to both polarities.
    pub(crate) fn junction_capacitors(&self, id: usize) -> [JunctionBranch; 2] {
        let [be, bc] = self.model.depletion_capacitances(self.polarity_factor());
        let mut branches = [
            JunctionBranch::new(CapacitorKey::BaseEmitter(id), self.node_b, self.node_e, be),
            JunctionBranch::new(
                CapacitorKey::BaseCollector(id),
                self.node_b,
                self.node_c,
                bc,
            ),
        ];
        if self.model.tf != 0.0 || self.model.tr != 0.0 {
            let JunctionParameters { is, vt, .. } = self.model.junction_parameters();
            let diffusion = |time, early| {
                (time != 0.0).then_some(DiffusionCharge {
                    time,
                    is,
                    vt,
                    early,
                    collector: self.node_c,
                })
            };
            branches[0].set_diffusion(diffusion(self.model.tf, self.early()));
            branches[1].set_diffusion(diffusion(self.model.tr, EarlyEffect::default()));
        }
        branches
    }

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

    /// Collector, base and emitter currents flowing into the device, followed
    /// by dIc/dVbe at fixed Vbc and dIc/dVc at fixed Vb and Ve, in siemens.
    /// Voltages use physical terminal signs for both NPN and PNP devices.
    pub fn ebers_moll(&self, vbe: f64, vbc: f64) -> (f64, f64, f64, f64, f64) {
        let ([ic, ib, ie], jacobian) = self.linearize(vbe, vbc);
        (ic, ib, ie, -jacobian[0][2], jacobian[0][0])
    }

    fn junction_terms(voltage: f64, scale: f64, vt: f64) -> (f64, f64) {
        junction::current_and_slope(voltage, scale, vt)
    }

    pub(crate) fn limit_bias(&self, be: f64, bc: f64, old: Option<&BJTState>) -> (f64, f64) {
        let sign = self.polarity_factor();
        let JunctionParameters { is, vt, .. } = self.model.junction_parameters();
        let limit =
            |raw, previous| sign * junction::limit_forward(sign * raw, sign * previous, is, vt);
        (
            limit(be, old.map_or_else(|| self.default_vbe(), |q| q.vbe)),
            limit(bc, old.map_or(0.0, |q| q.vbc)),
        )
    }

    fn polarity_factor(&self) -> f64 {
        match self.model.polarity {
            BJTPolarity::Npn => 1.0,
            BJTPolarity::Pnp => -1.0,
        }
    }

    fn default_vbe(&self) -> f64 {
        let JunctionParameters { is, vt, .. } = self.model.junction_parameters();
        junction::initial_bias(is, vt) * self.polarity_factor()
    }

    /// Evaluate currents and the DC Jacobian at the same bias. The Newton
    /// stamp needs both and can reuse the two junction exponentials.
    fn linearize(&self, vbe: f64, vbc: f64) -> ([f64; 3], [[f64; 3]; 3]) {
        let polarity = self.polarity_factor();
        let early = self.early();
        let factor = early.factor(vbe, vbc);
        let JunctionParameters { vt, is, bf, br } = self.model.junction_parameters();
        let (forward, gf) = Self::junction_terms(polarity * vbe, is, vt);
        let (reverse, gr) = Self::junction_terms(polarity * vbc, is, vt);
        let transport = polarity * (forward - reverse);
        let ibe = polarity * forward / bf;
        let ibc = polarity * reverse / br;
        let current = transport * factor;
        let currents = [current - ibc, ibe + ibc, -current - ibe];

        let gbe = gf / bf;
        let gbc = gr / br;
        let gm_f = gf.mul_add(factor, transport * early.be);
        let gm_r = gr.mul_add(factor, -transport * early.bc);
        let jacobian = [
            [gm_r + gbc, gm_f - gm_r - gbc, -gm_f],
            [-gbc, gbe + gbc, -gbe],
            [-gm_r, -gm_f - gbe + gm_r, gm_f + gbe],
        ];
        (currents, jacobian)
    }

    /// Currents flowing into the collector, base and emitter, in amperes.
    pub fn terminal_currents(&self, vbe: f64, vbc: f64) -> (f64, f64, f64) {
        let ([ic, ib, ie], _) = self.linearize(vbe, vbc);
        (ic, ib, ie)
    }

    fn stamp_linearized(&self, eq: &mut crate::stamping::EquationSystem, vbe: f64, vbc: f64) {
        let n = eq.num_nodes;
        let (currents, jacobian) = self.linearize(vbe, vbc);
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

    /// Physical BE, BC and signed BE-vs-BC charge derivatives at the
    /// accepted junction voltages, shared by ordinary and compiled AC.
    pub(crate) fn ac_charge_slopes(&self, vbe: f64, vbc: f64) -> [f64; 3] {
        let [be, bc] = self.junction_capacitors(0);
        let (_, cbe, cross) = be.linearize(vbe, vbc);
        let (_, cbc, _) = bc.linearize(vbc, 0.0);
        [cbe, cbc, cross]
    }

    /// Scale the three slopes individually before forming the C/B/E
    /// Jacobian. Regrouping these sums changes the small-signal stamp.
    pub(crate) fn ac_susceptances(slopes: [f64; 3], omega: f64) -> [[f64; 3]; 3] {
        let [ybe, ybc, ycross] = slopes.map(|c| omega * c);
        let mut jacobian = [[0.; 3]; 3];
        jacobian[1][1] += ycross;
        jacobian[1][0] -= ycross;
        jacobian[2][1] -= ycross;
        jacobian[2][0] += ycross;
        jacobian[1][1] += ybe + ybc;
        jacobian[1][2] -= ybe;
        jacobian[2][1] -= ybe;
        jacobian[2][2] += ybe;
        jacobian[1][0] -= ybc;
        jacobian[0][1] -= ybc;
        jacobian[0][0] += ybc;
        jacobian
    }

    fn stamp_small_signal(
        &self,
        eq: &mut crate::stamping::ComplexEquationSystem,
        vbe: f64,
        vbc: f64,
        omega: f64,
    ) {
        let n = eq.num_nodes;
        let (_, jacobian) = self.linearize(vbe, vbc);
        let susceptances = Self::ac_susceptances(self.ac_charge_slopes(vbe, vbc), omega);
        let nodes = [self.node_c, self.node_b, self.node_e];
        for (row_pos, &row_node) in nodes.iter().enumerate() {
            if row_node == 0 || row_node > n {
                continue;
            }

            let row = row_node - 1;
            for (col_pos, &col_node) in nodes.iter().enumerate() {
                if col_node > 0 && col_node <= n {
                    let y =
                        Complex64::new(jacobian[row_pos][col_pos], susceptances[row_pos][col_pos]);
                    eq.add_matrix(row, col_node - 1, y);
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

    fn get_temperature(&self) -> f64 {
        self.model.temperature_c
    }

    fn set_temperature(&mut self, temperature_c: f64) {
        self.model.temperature_c = temperature_c;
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

    fn stamp_transient_operating_point(
        &self,
        eq: &mut crate::stamping::EquationSystem,
        dt: f64,
        accepted: &ElementState,
        bias: &ElementState,
        element_id: usize,
    ) -> crate::Result<()> {
        let (vbe, vbc) = bias
            .bjt_state(element_id)
            .map(|trial| (trial.vbe, trial.vbc))
            .unwrap_or_else(|| (self.default_vbe(), 0.0));
        self.stamp_linearized(eq, vbe, vbc);
        for branch in self
            .junction_capacitors(element_id)
            .into_iter()
            .filter(JunctionBranch::active)
        {
            let voltage = if branch.n == self.node_e { vbe } else { vbc };
            branch.stamp(eq, dt, accepted, voltage, vbc);
        }
        Ok(())
    }

    fn stamp_transient(
        &self,
        eq: &mut crate::stamping::EquationSystem,
        dt: f64,
        state: &ElementState,
    ) {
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
        for branch in self
            .junction_capacitors(0)
            .into_iter()
            .filter(JunctionBranch::active)
        {
            branch.stamp_euler(eq, dt, state);
        }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}
