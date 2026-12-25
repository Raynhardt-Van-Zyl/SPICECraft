mod base_charge;
mod early;
mod series;
mod transit;
pub(crate) use base_charge::{BaseCharge, GummelPoon};
use base_charge::{Knee, Modulation};
use early::EarlyEffect;
pub(crate) use series::SeriesResistance;
pub(crate) use transit::TransitBias;

use super::depletion::JunctionCapacitance;
use super::*;
use crate::stamping::{ComplexEquationSystem, EquationSystem};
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
    // Logarithm of the IS scale and the ratio applied to both betas.
    is_exponent: f64,
    beta_scale: f64,
}

/// Transport charge in one physical junction of the Ebers–Moll model.
/// The transit time multiplies the transport current, not the base current.
/// In forward bias it can grow with that current and with the BC voltage.
#[derive(Clone, Copy)]
pub(super) struct DiffusionCharge {
    time: f64,
    is: f64,
    vt: f64,
    bias: TransitBias,
    early: EarlyEffect,
    knee: Knee,
    pub(super) collector: usize,
}

impl DiffusionCharge {
    // Only the BE branch can depend on the opposite (BC) voltage. Its
    // displacement current flows from base to emitter, never to collector.
    pub(super) fn linearize(self, voltage: f64, vbc: f64, polarity: f64) -> (f64, f64, f64) {
        let normalized = polarity * voltage;
        let forward = BJT::junction_terms(normalized, self.is, self.vt);
        // Reverse bias leaves the charge unmodulated.
        let (bias, d) = if normalized > 0.0 {
            let reverse = || BJT::junction_terms(polarity * vbc, self.is, self.vt);
            let d = self
                .knee
                .modulation(self.early, [voltage, vbc], polarity, forward, reverse);
            (self.bias, d)
        } else {
            (TransitBias::default(), Modulation::default())
        };
        let stored = bias.stored(forward, polarity * vbc);
        let q = polarity * self.time * stored.value;
        let mut cross = q * d.bc;
        if stored.bc != 0.0 {
            cross += self.time * stored.bc * d.factor;
        }
        (
            q * d.factor,
            (self.time * stored.be).mul_add(d.factor, q * d.be),
            cross,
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
                is_exponent: 0.0,
                beta_scale: 1.0,
            };
        }
        let vt_nom = VT * (nominal / 300.15);
        let ratio = kelvin / nominal;
        let is_exponent = self.xti * ratio.ln() + self.eg * (vt_nom.recip() - vt.recip());
        let is_scale = is_exponent.exp();
        let beta_scale = ratio.powf(self.xtb);
        JunctionParameters {
            vt,
            is: self.is * is_scale,
            bf: self.bf * beta_scale,
            br: self.br * beta_scale,
            is_exponent,
            beta_scale,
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
        let JunctionParameters { vt, is, bf, br, .. } = self.junction_parameters();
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

/// Either bipolar element with its optional base charge parameters and its
/// series resistances.
#[derive(Clone, Copy)]
pub(crate) struct Bipolar<'a> {
    pub device: &'a BJT,
    base: Option<&'a BaseCharge>,
    transit: TransitBias,
    pub series: SeriesResistance,
}

impl<'a> From<&'a BJT> for Bipolar<'a> {
    fn from(device: &'a BJT) -> Self {
        Self {
            device,
            base: None,
            transit: TransitBias::default(),
            series: SeriesResistance::default(),
        }
    }
}

impl<'a> Bipolar<'a> {
    pub fn of(element: &'a dyn Element) -> Option<Self> {
        let element = element.as_any();
        element
            .downcast_ref::<BJT>()
            .map(Self::from)
            .or_else(|| element.downcast_ref::<GummelPoon>().map(Self::from))
    }

    /// The device for distortion, or what has no distortion model.
    pub fn plain(self) -> Result<&'a BJT, &'static str> {
        if self.base.is_some() {
            Err("BJT knee currents or leakage")
        } else if !self.transit.is_constant() {
            Err("a BJT transit time that depends on the bias (XTF)")
        } else {
            Ok(self.device)
        }
    }

    pub fn valid_temperature_model(self) -> bool {
        let model = &self.device.model;
        model.valid_temperature_model()
            && self.transit.valid()
            && self
                .base
                .is_none_or(|base| base.valid(&model.junction_parameters()))
    }

    fn knee(self) -> Knee {
        self.base.map_or_else(Knee::default, BaseCharge::knee)
    }

    /// Signed voltages Vb - Ve and Vb - Vc apply to both polarities. Both
    /// charges are between the intrinsic nodes, given as C, B and E.
    pub fn junction_capacitors(
        self,
        id: usize,
        [node_c, node_b, node_e]: [usize; 3],
    ) -> [JunctionBranch; 2] {
        let model = &self.device.model;
        let [be, bc] = model.depletion_capacitances(self.device.polarity_factor());
        let mut branches = [
            JunctionBranch::new(CapacitorKey::BaseEmitter(id), node_b, node_e, be),
            JunctionBranch::new(CapacitorKey::BaseCollector(id), node_b, node_c, bc),
        ];
        if model.tf != 0.0 || model.tr != 0.0 {
            let JunctionParameters { is, vt, .. } = model.junction_parameters();
            let diffusion = |time, bias, early, knee| {
                (time != 0.0).then_some(DiffusionCharge {
                    time,
                    is,
                    vt,
                    bias,
                    early,
                    knee,
                    collector: node_c,
                })
            };
            let forward = diffusion(model.tf, self.transit, self.device.early(), self.knee());
            let reverse = diffusion(
                model.tr,
                TransitBias::default(),
                EarlyEffect::default(),
                Knee::default(),
            );
            branches[0].set_diffusion(forward);
            branches[1].set_diffusion(reverse);
        }
        branches
    }

    /// Evaluate currents and the DC Jacobian at the same bias. The Newton
    /// stamp needs both and can reuse the two junction exponentials.
    fn linearize(self, vbe: f64, vbc: f64) -> ([f64; 3], [[f64; 3]; 3]) {
        let polarity = self.device.polarity_factor();
        let parameters = self.device.model.junction_parameters();
        let JunctionParameters { vt, is, bf, br, .. } = parameters;
        let (forward, gf) = BJT::junction_terms(polarity * vbe, is, vt);
        let (reverse, gr) = BJT::junction_terms(polarity * vbc, is, vt);
        let d = self.knee().modulation(
            self.device.early(),
            [vbe, vbc],
            polarity,
            (forward, gf),
            || (reverse, gr),
        );
        let transport = polarity * (forward - reverse);
        let mut ibe = polarity * forward / bf;
        let mut ibc = polarity * reverse / br;
        let current = transport * d.factor;
        let mut gbe = gf / bf;
        let mut gbc = gr / br;
        if let Some(base) = self.base {
            let [be, bc] = base.leakage(&parameters);
            let (current, slope) = BJT::junction_terms(polarity * vbe, be.0, be.1);
            ibe += polarity * current;
            gbe += slope;
            let (current, slope) = BJT::junction_terms(polarity * vbc, bc.0, bc.1);
            ibc += polarity * current;
            gbc += slope;
        }
        let currents = [current - ibc, ibe + ibc, -current - ibe];

        let gm_f = gf.mul_add(d.factor, transport * d.be);
        let gm_r = gr.mul_add(d.factor, -transport * d.bc);
        let jacobian = [
            [gm_r + gbc, gm_f - gm_r - gbc, -gm_f],
            [-gbc, gbe + gbc, -gbe],
            [-gm_r, -gm_f - gbe + gm_r, gm_f + gbe],
        ];
        (currents, jacobian)
    }

    /// Currents flowing into the collector, base and emitter, in amperes.
    /// The two voltages are at the intrinsic junctions.
    pub fn terminal_currents(self, vbe: f64, vbc: f64) -> [f64; 3] {
        self.linearize(vbe, vbc).0
    }

    /// Reserved intrinsic nodes of this element, or new unknowns if it is
    /// stamped on its own.
    fn intrinsic_nodes(self, eq: &mut EquationSystem, id: Option<usize>) -> [usize; 3] {
        id.and_then(|id| eq.intrinsic_nodes(id)).unwrap_or_else(|| {
            self.series
                .split(self.nodes(), || eq.add_auxiliary_unknown())
        })
    }

    fn stamp_linearized(self, eq: &mut EquationSystem, nodes: [usize; 3], vbe: f64, vbc: f64) {
        let n = eq.num_nodes;
        let (currents, jacobian) = self.linearize(vbe, vbc);
        self.series.stamp(eq, self.nodes(), nodes);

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
    pub(crate) fn ac_charge_slopes(self, vbe: f64, vbc: f64) -> [f64; 3] {
        let [be, bc] = self.junction_capacitors(0, self.nodes());
        let (_, cbe, cross) = be.linearize(vbe, vbc);
        let (_, cbc, _) = bc.linearize(vbc, 0.0);
        [cbe, cbc, cross]
    }

    fn stamp_small_signal(
        self,
        eq: &mut ComplexEquationSystem,
        id: Option<usize>,
        (vbe, vbc): (f64, f64),
        omega: f64,
    ) {
        let nodes = id
            .and_then(|id| eq.intrinsic_nodes(id))
            .unwrap_or_else(|| self.series.split(self.nodes(), || eq.allocate_branch()));
        self.series.stamp_ac(eq, self.nodes(), nodes);
        let n = eq.num_nodes;
        let (_, jacobian) = self.linearize(vbe, vbc);
        let susceptances = BJT::ac_susceptances(self.ac_charge_slopes(vbe, vbc), omega);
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

    /// Public collector, base and emitter nodes, in front of the resistances.
    pub fn nodes(self) -> [usize; 3] {
        [self.device.node_c, self.device.node_b, self.device.node_e]
    }

    fn bias(self, state: &ElementState, id: usize) -> (f64, f64) {
        state
            .bjt_state(id)
            .map_or_else(|| (self.device.default_vbe(), 0.0), |q| (q.vbe, q.vbc))
    }

    fn stamp_step(
        self,
        eq: &mut EquationSystem,
        dt: f64,
        accepted: &ElementState,
        bias: &ElementState,
        id: usize,
    ) {
        let (vbe, vbc) = self.bias(bias, id);
        let nodes = self.intrinsic_nodes(eq, Some(id));
        self.stamp_linearized(eq, nodes, vbe, vbc);
        for branch in self
            .junction_capacitors(id, nodes)
            .into_iter()
            .filter(JunctionBranch::active)
        {
            let voltage = if branch.n == nodes[2] { vbe } else { vbc };
            branch.stamp(eq, dt, accepted, voltage, vbc);
        }
    }

    fn stamp_euler(self, eq: &mut EquationSystem, dt: f64, state: &ElementState) {
        let voltage = |node, default| state.node_voltages.get(&node).copied().unwrap_or(default);
        let vc = voltage(self.device.node_c, 0.0);
        let vb = voltage(self.device.node_b, self.device.default_vbe());
        let ve = voltage(self.device.node_e, 0.0);
        let nodes = self.intrinsic_nodes(eq, None);
        self.stamp_linearized(eq, nodes, vb - ve, vb - vc);
        // Only the public voltages of the last step are known here. Take the
        // junctions at the same bias.
        let bias = self.junction_capacitors(0, self.nodes());
        let branches = self.junction_capacitors(0, nodes).into_iter().zip(bias);
        for (branch, bias) in branches.filter(|(branch, _)| branch.active()) {
            branch.stamp_euler_at(eq, dt, bias.voltage(state), bias.control_voltage(state));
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

    /// Collector, base and emitter currents flowing into the device, followed
    /// by dIc/dVbe at fixed Vbc and dIc/dVc at fixed Vb and Ve, in siemens.
    /// Voltages use physical terminal signs for both NPN and PNP devices.
    pub fn ebers_moll(&self, vbe: f64, vbc: f64) -> (f64, f64, f64, f64, f64) {
        let ([ic, ib, ie], jacobian) = Bipolar::from(self).linearize(vbe, vbc);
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

    /// Currents flowing into the collector, base and emitter, in amperes.
    pub fn terminal_currents(&self, vbe: f64, vbc: f64) -> (f64, f64, f64) {
        let [ic, ib, ie] = Bipolar::from(self).terminal_currents(vbe, vbc);
        (ic, ib, ie)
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
}

macro_rules! bipolar_element {
    ($device:ty, $base:ident => $bjt:expr) => {
        impl Element for $device {
            fn element_type(&self) -> ElementType {
                ElementType::BJT
            }

            fn get_nodes(&self) -> Vec<usize> {
                let $base = self;
                let q = &$bjt;
                vec![q.node_c, q.node_b, q.node_e, q.node_sub]
            }

            fn get_name(&self) -> &str {
                let $base = self;
                &$bjt.name
            }

            fn get_temperature(&self) -> f64 {
                let $base = self;
                $bjt.model.temperature_c
            }

            fn set_temperature(&mut self, temperature_c: f64) {
                let $base = self;
                $bjt.model.temperature_c = temperature_c;
            }

            fn stamp_dc(&self, eq: &mut EquationSystem) {
                let q = Bipolar::from(self);
                let nodes = q.intrinsic_nodes(eq, None);
                q.stamp_linearized(eq, nodes, q.device.default_vbe(), 0.0);
            }

            fn stamp_operating_point(
                &self,
                eq: &mut EquationSystem,
                state: &ElementState,
                element_id: usize,
            ) {
                let q = Bipolar::from(self);
                let (vbe, vbc) = q.bias(state, element_id);
                let nodes = q.intrinsic_nodes(eq, Some(element_id));
                q.stamp_linearized(eq, nodes, vbe, vbc);
            }

            fn stamp_ac(&self, eq: &mut ComplexEquationSystem, omega: f64) {
                let q = Bipolar::from(self);
                q.stamp_small_signal(eq, None, (q.device.default_vbe(), 0.0), omega);
            }

            fn stamp_ac_operating_point(
                &self,
                eq: &mut ComplexEquationSystem,
                omega: f64,
                state: &ElementState,
                element_id: usize,
            ) {
                let q = Bipolar::from(self);
                let bias = q.bias(state, element_id);
                q.stamp_small_signal(eq, Some(element_id), bias, omega);
            }

            fn stamp_transient_operating_point(
                &self,
                eq: &mut EquationSystem,
                dt: f64,
                accepted: &ElementState,
                bias: &ElementState,
                element_id: usize,
            ) -> crate::Result<()> {
                Bipolar::from(self).stamp_step(eq, dt, accepted, bias, element_id);
                Ok(())
            }

            fn stamp_transient(&self, eq: &mut EquationSystem, dt: f64, state: &ElementState) {
                Bipolar::from(self).stamp_euler(eq, dt, state);
            }

            fn as_any(&self) -> &dyn Any {
                self
            }
        }
    };
}

bipolar_element!(BJT, q => q);
bipolar_element!(GummelPoon, q => q.bjt);
