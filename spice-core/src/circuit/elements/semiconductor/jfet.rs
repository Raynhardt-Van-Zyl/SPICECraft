use super::depletion::JunctionCapacitance;
use super::*;
use crate::stamping::{ComplexEquationSystem, EquationSystem};
use num_complex::Complex64;
use std::any::Any;

pub struct JFET {
    pub name: String,
    pub node_d: usize,
    pub node_g: usize,
    pub node_s: usize,
    pub model: JFETModel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JFETPolarity {
    NChannel,
    PChannel,
}

#[derive(Debug, Clone)]
pub struct JFETModel {
    pub polarity: JFETPolarity,
    pub is: f64,
    pub beta: f64,
    pub lambda: f64,
    /// Pinch-off voltage in channel coordinates. A depletion device uses
    /// a negative value for either channel polarity.
    pub vto: f64,
    /// Series resistance remains external to the intrinsic channel.
    pub rd: f64,
    pub rs: f64,
    /// Zero-bias gate-drain and gate-source depletion capacitances in farads.
    pub cgd: f64,
    pub cgs: f64,
    /// Nominal gate potential in volts and forward continuation fraction.
    pub pb: f64,
    pub fc: f64,
    /// Reference and operating temperatures in °C.
    pub tnom: f64,
    pub temperature_c: f64,
    /// Gate-junction emission coefficient, activation energy in eV and
    /// exponent of the absolute temperature ratio.
    pub n: f64,
    pub eg: f64,
    pub xti: f64,
    /// Normalized pinch-off temperature coefficients in V/K. An explicit
    /// VTOTC (even zero) takes precedence over TCV with the opposite sign.
    pub tcv: f64,
    pub vtotc: Option<f64>,
    /// Channel mobility exponent and optional exponential percent change
    /// per kelvin, with BETATCE taking precedence over BEX.
    pub bex: f64,
    pub betatce: Option<f64>,
}

impl Default for JFETModel {
    fn default() -> Self {
        Self {
            polarity: JFETPolarity::NChannel,
            is: 1e-14,
            beta: 1e-4,
            lambda: 0.0,
            vto: -2.0,
            rd: 0.0,
            rs: 0.0,
            cgd: 0.0,
            cgs: 0.0,
            pb: 1.0,
            fc: 0.5,
            tnom: 27.0,
            temperature_c: 27.0,
            n: 1.0,
            eg: 1.11,
            // In SPICE's JFET model an omitted XTI contributes no ratio factor.
            xti: 0.0,
            tcv: 0.0,
            vtotc: None,
            bex: 0.0,
            betatce: None,
        }
    }
}

impl JFETModel {
    pub(crate) fn channel_parameters(&self) -> (f64, f64) {
        let delta = self.temperature_c - self.tnom;
        if delta == 0.0 {
            return (self.beta, self.vto);
        }
        let threshold = self.vto + self.vtotc.unwrap_or(-self.tcv) * delta;
        let factor = match self.betatce {
            Some(percent) => 1.01_f64.powf(percent * delta),
            None => ((self.temperature_c + 273.15) / (self.tnom + 273.15)).powf(self.bex),
        };
        (self.beta * factor, threshold)
    }

    fn junction_parameters(&self) -> (f64, f64) {
        let kelvin = self.temperature_c + 273.15;
        let nvt = self.n * (VT * (kelvin / 300.15));
        if self.temperature_c == self.tnom || self.is == 0.0 {
            return (self.is, nvt);
        }
        let ratio = kelvin / (self.tnom + 273.15);
        let scale = self.xti * ratio.ln() + self.eg * (ratio - 1.0) / nvt;
        let saturation = if scale.abs() > 700.0 {
            (self.is.ln() + scale).exp()
        } else {
            self.is * scale.exp()
        };
        (saturation, nvt)
    }

    fn depletion_capacitances(&self) -> [JunctionCapacitance; 2] {
        let polarity = match self.polarity {
            JFETPolarity::NChannel => 1.0,
            JFETPolarity::PChannel => -1.0,
        };
        [self.cgs, self.cgd].map(|zero_bias| {
            JunctionCapacitance {
                zero_bias,
                potential: self.pb,
                grading: 0.5,
                fc: self.fc,
                polarity,
            }
            .at_temperature(self.tnom, self.temperature_c)
        })
    }

    pub(crate) fn valid_temperature_model(&self) -> bool {
        let (beta, threshold) = self.channel_parameters();
        let (is, nvt) = self.junction_parameters();
        [self.temperature_c, self.tnom]
            .into_iter()
            .all(|t| t.is_finite() && t > -273.15)
            && [self.n, self.beta, beta, nvt]
                .into_iter()
                .all(|x| x.is_finite() && x > 0.0)
            && [self.eg, self.is, self.lambda]
                .into_iter()
                .all(|x| x.is_finite() && x >= 0.0)
            && [self.vto, self.xti, self.tcv, self.bex, threshold]
                .into_iter()
                .all(f64::is_finite)
            && self.pb.is_finite()
            && self.pb > 0.0
            && self
                .depletion_capacitances()
                .iter()
                .all(JunctionCapacitance::valid)
            && self.vtotc.is_none_or(f64::is_finite)
            && self.betatce.is_none_or(f64::is_finite)
            && is.is_finite()
            && (is > 0.0 || self.is == 0.0)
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

    pub(crate) fn polarity(&self) -> f64 {
        match self.model.polarity {
            JFETPolarity::NChannel => 1.0,
            JFETPolarity::PChannel => -1.0,
        }
    }

    /// Gate storage follows the physical leads even when Vds changes sign.
    pub(crate) fn junction_capacitors(&self, id: usize) -> [JunctionBranch; 2] {
        let [gs, gd] = self.model.depletion_capacitances();
        [
            JunctionBranch::new(
                CapacitorKey::JfetGateSource(id),
                self.node_g,
                self.node_s,
                gs,
            ),
            JunctionBranch::new(
                CapacitorKey::JfetGateDrain(id),
                self.node_g,
                self.node_d,
                gd,
            ),
        ]
    }

    /// The voltage above pinch-off at the end of the channel that conducts first.
    pub(crate) fn overdrive(&self, junctions: [f64; 2]) -> f64 {
        let [source, drain] = junctions.map(|voltage| self.polarity() * voltage);
        source.max(drain) - self.model.channel_parameters().1
    }

    /// Intrinsic drain-to-source channel current and its partial derivatives
    /// with respect to Vgs and Vds, excluding the gate junctions.
    pub fn ids(&self, vgs: f64, vds: f64) -> (f64, f64, f64) {
        let polarity = self.polarity();
        let (beta, threshold) = self.model.channel_parameters();
        let drain = polarity * vds;
        // The injecting terminal is the local source. Reverse operation uses
        // Vgd for gate drive, so dId/dVds also includes the local gm.
        let overdrive = polarity * vgs - drain.min(0.0) - threshold;
        if overdrive <= 0.0 {
            return (0.0, 0.0, 0.0);
        }
        let x = drain.abs();
        let h = x.min(overdrive);
        let modulation = 1.0 + self.model.lambda * x;
        // In the ohmic region I0 = β x (2u − x). Both current and slope
        // meet the saturation law β u² at x = u.
        let base = beta * h * (2.0 * overdrive - h);
        let gm = 2.0 * beta * h * modulation;
        let gds = 2.0 * beta * (overdrive - h) * modulation + self.model.lambda * base;
        let current = polarity * base * modulation;
        if drain < 0.0 {
            (-current, -gm, gds + gm)
        } else {
            (current, gm, gds)
        }
    }

    /// Limit large forward steps of the two physical gate junctions.
    /// A converged voltage has no fixed upper bound.
    pub(crate) fn limit_gate_bias(&self, raw: [f64; 2], old: [f64; 2]) -> [f64; 2] {
        let (is, nvt) = self.model.junction_parameters();
        let sign = self.polarity();
        std::array::from_fn(|i| {
            sign * junction::limit_forward(sign * raw[i], sign * old[i], is, nvt)
        })
    }

    fn gate_junction(&self, voltage: f64, (is, nvt): (f64, f64)) -> (f64, f64) {
        // Positive current flows from the gate into an N channel. Mirror
        // both voltage and current for a P channel, preserving conductance.
        let sign = self.polarity();
        let x = sign * voltage / nvt;
        let (current, conductance) = if x >= -3.0 {
            let (i, g) = junction::current_and_slope(sign * voltage, is, nvt);
            (sign * i, g)
        } else {
            // The level-1 reverse branch joins the exponential in both
            // value and first derivative at three thermal voltages.
            let a = (3.0 / (std::f64::consts::E * x)).powi(3);
            (-sign * is * (1.0 + a), 3.0 * is * a / (x * nvt))
        };
        ((-conductance).mul_add(voltage, current), conductance)
    }

    /// Second and third gate-junction derivatives at a smooth bias. The
    /// reverse continuation is C1 at −3 NVT. Higher orders there depend on
    /// which side of the join is selected.
    pub(crate) fn gate_derivatives(&self, voltage: f64) -> Option<(f64, f64)> {
        let parameters = self.model.junction_parameters();
        let (is, nvt) = parameters;
        if is == 0.0 {
            return Some((0.0, 0.0));
        }
        let sign = self.polarity();
        let local = sign * voltage;
        if (local + 3.0 * nvt).abs() <= 1e-6 {
            return None;
        }
        let (_, g) = self.gate_junction(voltage, parameters);
        let (second, third) = if local < -3.0 * nvt {
            // In the reverse continuation the conductance varies as V^(-4).
            let second = -4.0 * g / voltage;
            (second, -5.0 * second / voltage)
        } else {
            (sign * g / nvt, g / nvt / nvt)
        };
        (second.is_finite() && third.is_finite()).then_some((second, third))
    }

    fn bias(&self, state: &ElementState, id: Option<usize>) -> Bias {
        let voltage = |node| {
            if node == 0 {
                return 0.0;
            }
            state.node_voltages.get(&node).copied().unwrap_or(0.0)
        };
        let [d, g, s] = [self.node_d, self.node_g, self.node_s].map(voltage);
        let raw = [g - s, g - d];
        let [vgs, vgd] = id
            .and_then(|id| state.fet_junction_biases.get(&id))
            .copied()
            .unwrap_or(raw);
        // A limited step must also limit channel overdrive. Use the
        // physical Vds directly at convergence to avoid cancellation.
        let vds = if [vgs, vgd] == raw { d - s } else { vgs - vgd };
        Bias { vgs, vgd, vds }
    }

    fn branches(&self, Bias { vgs, vgd, vds }: Bias) -> [Branch; 3] {
        let (ids, gm, gds) = self.ids(vgs, vds);
        let junction = self.model.junction_parameters();
        let (gs_offset, ggs) = self.gate_junction(vgs, junction);
        let (gd_offset, ggd) = self.gate_junction(vgd, junction);
        [
            Branch {
                from: self.node_d,
                to: self.node_s,
                derivative: [gds, gm, -(gds + gm)],
                offset: ids - gds * vds - gm * vgs,
            },
            Branch {
                from: self.node_g,
                to: self.node_s,
                derivative: [0.0, ggs, -ggs],
                offset: gs_offset,
            },
            Branch {
                from: self.node_g,
                to: self.node_d,
                derivative: [-ggd, ggd, 0.0],
                offset: gd_offset,
            },
        ]
    }

    fn linearize(&self, bias: Bias, mut row: impl FnMut(usize, [(usize, f64); 3], f64)) {
        for branch in self.branches(bias) {
            let [gd, gg, gs] = branch.derivative;
            for (node, sign) in [(branch.from, 1.0), (branch.to, -1.0)] {
                if node != 0 {
                    let gains = [
                        (self.node_d, sign * gd),
                        (self.node_g, sign * gg),
                        (self.node_s, sign * gs),
                    ];
                    row(node - 1, gains, -sign * branch.offset);
                }
            }
        }
    }

    fn stamp_real(&self, eq: &mut EquationSystem, bias: Bias) {
        self.linearize(bias, |row, gains, rhs| {
            for (node, gain) in gains {
                if node != 0 && gain != 0.0 {
                    eq.add_matrix(row, node - 1, gain);
                }
            }
            eq.add_rhs(row, rhs);
        });
    }

    fn stamp_small_signal(&self, eq: &mut ComplexEquationSystem, omega: f64, bias: Bias) {
        self.linearize(bias, |row, gains, _| {
            for (node, gain) in gains {
                if node != 0 && gain != 0.0 {
                    eq.add_matrix(row, node - 1, Complex64::new(gain, 0.0));
                }
            }
        });
        for (p, n, c) in self.ac_capacitances([bias.vgs, bias.vgd]) {
            eq.stamp_capacitor(p, n, omega * c);
        }
    }

    /// Physical GS and GD tangents, in the order of the ordinary AC stamp.
    pub(crate) fn ac_capacitances(
        &self,
        gate: [f64; 2],
    ) -> impl Iterator<Item = (usize, usize, f64)> {
        self.storage_at_bias(0, gate).map(|(branch, voltage)| {
            let (_, c, _) = branch.linearize(voltage, 0.0);
            (branch.p, branch.n, c)
        })
    }

    fn storage_at_bias(
        &self,
        id: usize,
        gate: [f64; 2],
    ) -> impl Iterator<Item = (JunctionBranch, f64)> {
        self.junction_capacitors(id)
            .into_iter()
            .zip(gate)
            .filter(|(branch, _)| branch.active())
    }
}

#[derive(Default, Clone, Copy)]
struct Bias {
    vgs: f64,
    vgd: f64,
    vds: f64,
}

/// A terminal current linearized as dI/dV · [Vd, Vg, Vs] + offset.
struct Branch {
    from: usize,
    to: usize,
    derivative: [f64; 3],
    offset: f64,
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

    fn stamp_dc(&self, eq: &mut EquationSystem) {
        self.stamp_real(eq, Bias::default());
    }

    fn stamp_operating_point(&self, eq: &mut EquationSystem, state: &ElementState, id: usize) {
        self.stamp_real(eq, self.bias(state, Some(id)));
    }

    fn stamp_ac(&self, eq: &mut ComplexEquationSystem, omega: f64) {
        self.stamp_small_signal(eq, omega, Bias::default());
    }

    fn stamp_ac_operating_point(
        &self,
        eq: &mut ComplexEquationSystem,
        omega: f64,
        state: &ElementState,
        id: usize,
    ) {
        self.stamp_small_signal(eq, omega, self.bias(state, Some(id)));
    }

    fn stamp_transient_operating_point(
        &self,
        eq: &mut EquationSystem,
        dt: f64,
        accepted: &ElementState,
        bias: &ElementState,
        id: usize,
    ) -> crate::Result<()> {
        let tangent = self.bias(bias, Some(id));
        self.stamp_real(eq, tangent);
        for (branch, voltage) in self.storage_at_bias(id, [tangent.vgs, tangent.vgd]) {
            branch.stamp(eq, dt, accepted, voltage, 0.0);
        }
        Ok(())
    }

    fn stamp_transient(&self, eq: &mut EquationSystem, dt: f64, state: &ElementState) {
        self.stamp_real(eq, self.bias(state, None));
        for branch in self
            .junction_capacitors(0)
            .into_iter()
            .filter(JunctionBranch::active)
        {
            branch.stamp_euler(eq, dt, state);
        }
    }

    fn set_temperature(&mut self, celsius: f64) {
        self.model.temperature_c = celsius;
    }

    fn get_temperature(&self) -> f64 {
        self.model.temperature_c
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}
