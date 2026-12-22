mod body;
use super::depletion::JunctionCapacitance;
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
    /// Width of one channel in metres.
    pub width: f64,
    /// Drawn channel length in metres, before lateral diffusion.
    pub length: f64,
    /// Lateral diffusion at each end of the channel in metres.
    pub ld: f64,
    /// Instance multiplier M, the equivalent number of parallel channels.
    pub multiplier: f64,
    /// Gate-to-source overlap capacitance per metre of channel width.
    pub cgso: f64,
    /// Gate-to-drain overlap capacitance per metre of channel width.
    pub cgdo: f64,
    /// Gate-to-bulk overlap capacitance per metre of effective channel length.
    pub cgbo: f64,
    /// Saturation current per body junction of one device, in amperes.
    pub is: f64,
    /// Junction saturation current density, in amperes per square metre.
    pub js: f64,
    /// Drain diffusion area of one device, in square metres.
    pub drain_area: f64,
    /// Source diffusion area of one device, in square metres.
    pub source_area: f64,
    /// Zero-bias bulk-drain bottom capacitance of one device in farads.
    pub cbd: f64,
    /// Zero-bias bulk-source bottom capacitance of one device in farads.
    pub cbs: f64,
    /// Zero-bias drain sidewall capacitance of one device in farads.
    pub cbd_sidewall: f64,
    /// Zero-bias source sidewall capacitance of one device in farads.
    pub cbs_sidewall: f64,
    /// Built-in bulk junction potential in volts.
    pub pb: f64,
    /// Bottom junction grading coefficient.
    pub mj: f64,
    /// Sidewall grading coefficient, independent of MJ.
    pub mjsw: f64,
    /// Forward bias depletion continuation as a fraction of PB.
    pub fc: f64,
    /// Reference temperature for channel and junction parameters, in degrees Celsius.
    pub tnom: f64,
    /// Operating temperature of this instance, in degrees Celsius.
    pub temperature_c: f64,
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
            ld: 0.0,
            multiplier: 1.0,
            cgso: 0.0,
            cgdo: 0.0,
            cgbo: 0.0,
            is: 0.0,
            js: 0.0,
            drain_area: 0.0,
            source_area: 0.0,
            cbd: 0.0,
            cbs: 0.0,
            cbd_sidewall: 0.0,
            cbs_sidewall: 0.0,
            pb: 0.8,
            mj: 0.5,
            mjsw: 0.5,
            fc: 0.5,
            tnom: 27.0,
            temperature_c: 27.0,
        }
    }
}

struct ChannelParameters {
    beta: f64,
    phi: f64,
    threshold: f64,
}

impl MosfetModel {
    /// Conducting channel length in metres. Both source and drain diffuse
    /// under the gate by LD. The result must be positive for a valid model.
    pub fn effective_length(&self) -> f64 {
        self.length - 2.0 * self.ld
    }

    fn polarity_sign(&self) -> f64 {
        match self.polarity {
            MosfetPolarity::Nmos => 1.0,
            MosfetPolarity::Pmos => -1.0,
        }
    }

    /// Long-channel silicon model. Express the threshold in the direction
    /// of inversion, retaining the existing enhancement-mode |VTO| convention.
    fn channel_parameters(&self) -> ChannelParameters {
        let mut parameters = ChannelParameters {
            beta: self.kp * self.width / self.effective_length() * self.multiplier,
            phi: self.phi,
            threshold: self.vt0.abs(),
        };
        if self.temperature_c == self.tnom {
            return parameters;
        }

        // Silicon bandgap in eV (Varshni relation). With fixed substrate
        // doping, phi = 2 kT/q ln(N / ni) and ni ∝ T^(3/2) exp(-Eg/2kT).
        let t = self.temperature_c + 273.15;
        let t0 = self.tnom + 273.15;
        let ratio = t / t0;
        let vt = VT * (t / 300.15);
        let eg = Self::bandgap(t);
        let eg0 = Self::bandgap(t0);
        let phi = ratio * (self.phi - eg0) + eg - 3.0 * vt * ratio.ln();
        // Mobility sets beta. The gate work-function correction changes
        // sign between polarities in this normalized voltage convention.
        parameters.beta /= ratio * ratio.sqrt();
        parameters.phi = phi;
        parameters.threshold += 0.5 * (phi - self.phi + self.polarity_sign() * (eg0 - eg))
            + self.gamma * (phi.sqrt() - self.phi.sqrt());
        parameters
    }

    // Retain the coefficients to distinguish disabled branches from
    // nonzero capacitances that underflow after geometry scaling.
    fn overlap_capacitances(&self) -> [(f64, f64); 3] {
        [
            (self.cgso, self.width),
            (self.cgdo, self.width),
            (self.cgbo, self.effective_length()),
        ]
        .map(|(coefficient, extent)| (coefficient, coefficient * extent * self.multiplier))
    }

    // Each diffusion has two grading coefficients. Apply the temperature
    // correction independently before combining the terminal charges.
    fn nominal_body_capacitances(&self) -> [[f64; 2]; 2] {
        [[self.cbs, self.cbs_sidewall], [self.cbd, self.cbd_sidewall]]
    }

    fn body_capacitances(&self) -> [[JunctionCapacitance; 2]; 2] {
        let junction = |capacitance: f64, grading| {
            JunctionCapacitance {
                zero_bias: capacitance * self.multiplier,
                potential: self.pb,
                grading,
                fc: self.fc,
                polarity: self.polarity_sign(),
            }
            .at_temperature(self.tnom, self.temperature_c)
        };
        self.nominal_body_capacitances()
            .map(|[bottom, sidewall]| [junction(bottom, self.mj), junction(sidewall, self.mjsw)])
    }

    pub(crate) fn valid_temperature_model(&self) -> bool {
        let parameters = self.channel_parameters();
        [self.temperature_c, self.tnom]
            .into_iter()
            .all(|t| t.is_finite() && t > -273.15)
            && [
                self.kp,
                self.width,
                self.length,
                self.effective_length(),
                self.multiplier,
                self.pb,
                self.phi,
                parameters.beta,
                parameters.phi,
            ]
            .into_iter()
            .all(|value| value.is_finite() && value > 0.0)
            && [self.lambda, self.gamma, self.ld]
                .into_iter()
                .all(|value| value.is_finite() && value >= 0.0)
            && self
                .overlap_capacitances()
                .into_iter()
                .all(|(coefficient, capacitance)| {
                    coefficient == 0.0 || (capacitance.is_finite() && capacitance > 0.0)
                })
            && self
                .nominal_body_capacitances()
                .into_iter()
                .zip(self.body_capacitances())
                .all(|(nominal, pair)| {
                    (pair[0].zero_bias + pair[1].zero_bias).is_finite()
                        && nominal.into_iter().zip(pair).all(|(value, junction)| {
                            value >= 0.0
                                && junction.valid()
                                && (value == 0.0 || junction.zero_bias > 0.0)
                        })
                })
            && self.valid_body_currents()
            && parameters.threshold.is_finite()
    }
}

/// Channel coordinates are measured from the injecting terminal, which
/// becomes the drain pin when the device is operated in reverse.
pub(crate) struct ChannelBias {
    pub(crate) reverse: bool,
    pub(crate) polarity: f64,
    pub(crate) overdrive: f64,
    pub(crate) drain: f64,
    pub(crate) beta: f64,
    body_factor: f64,
}

struct Linearization {
    ids: f64,
    gm: f64,
    gds: f64,
    gmb: f64,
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

    pub(crate) fn channel_bias(&self, vgs: f64, vds: f64, vbs: f64) -> ChannelBias {
        let polarity = self.model.polarity_sign();
        let drain = polarity * vds;
        let reference = drain.min(0.0);
        let body = polarity * vbs - reference;
        let ChannelParameters {
            beta,
            phi,
            threshold,
        } = self.model.channel_parameters();
        let root = phi.sqrt();
        // For forward substrate bias continue the square root along its
        // tangent at zero. This models channel charge only, not junctions.
        let (depletion, slope) = if body <= 0.0 {
            let value = (phi - body).sqrt();
            (value, 0.5 / value)
        } else {
            let value = root - body * 0.5 / root;
            if value > 0.0 {
                (value, 0.5 / root)
            } else {
                (0.0, 0.0)
            }
        };
        let threshold = threshold + self.model.gamma * (depletion - root);
        ChannelBias {
            reverse: drain < 0.0,
            polarity,
            overdrive: polarity * vgs - reference - threshold,
            drain: drain.abs(),
            beta,
            body_factor: self.model.gamma * slope,
        }
    }

    fn linearization(&self, vgs: f64, vds: f64, vbs: f64) -> Linearization {
        let bias = self.channel_bias(vgs, vds, vbs);
        let ChannelBias {
            overdrive,
            drain,
            beta,
            ..
        } = bias;
        // Integrating channel charge up to pinch-off gives the same
        // expression for cutoff, linear and saturation regions.
        let conducting = if overdrive <= 0.0 { 0.0 } else { overdrive };
        let drop = drain.min(conducting);
        let current = beta * drop * (conducting - 0.5 * drop);
        let modulation = 1.0 + self.model.lambda * drain;
        let gm = beta * drop * modulation;
        let gmb = gm * bias.body_factor;
        let gds = beta * (conducting - drop) * modulation + self.model.lambda * current;
        // In reverse, the local Vgd and Vbd both vary with external Vds.
        let direction = if bias.reverse { -1.0 } else { 1.0 };
        Linearization {
            ids: bias.polarity * direction * current * modulation,
            gm: direction * gm,
            gds: if bias.reverse { gds + gm + gmb } else { gds },
            gmb: direction * gmb,
        }
    }

    /// Drain current and its derivatives with respect to the external
    /// gate-source and drain-source voltages, holding body-source bias fixed.
    pub fn ids(&self, vgs: f64, vds: f64, vbs: f64) -> (f64, f64, f64) {
        let point = self.linearization(vgs, vds, vbs);
        (point.ids, point.gm, point.gds)
    }

    fn stamp_coefficients(&self, vgs: f64, vds: f64, vbs: f64) -> ([(usize, f64); 4], f64) {
        let Linearization { ids, gm, gds, gmb } = self.linearization(vgs, vds, vbs);
        // Apply the conductance floor to the local channel in either
        // direction, retaining the current at the point of linearization.
        let gds = gds.max(1e-12 + (-gm - gmb).max(0.0));
        let equivalent = ids - (gds * vds + gm * vgs + gmb * vbs);
        (
            [
                (self.node_d, gds),
                (self.node_g, gm),
                (self.node_s, -(gds + gm + gmb)),
                (self.node_b, gmb),
            ],
            equivalent,
        )
    }

    // The overlap follows the physical diffusion pins, even if the channel
    // reverses direction during the timestep.
    pub(crate) fn overlap_capacitors(&self, id: usize) -> [JunctionBranch; 3] {
        let [gs, gd, gb] = self
            .model
            .overlap_capacitances()
            .map(|(_, capacitance)| capacitance);
        [
            JunctionBranch::constant(CapacitorKey::GateSource(id), self.node_g, self.node_s, gs),
            JunctionBranch::constant(CapacitorKey::GateDrain(id), self.node_g, self.node_d, gd),
            JunctionBranch::constant(CapacitorKey::GateBulk(id), self.node_g, self.node_b, gb),
        ]
    }

    /// Physical bulk junctions remain on the same pins in reverse operation.
    pub(crate) fn body_capacitors(&self, id: usize) -> [JunctionBranch; 2] {
        let [[bs, bs_wall], [bd, bd_wall]] = self.model.body_capacitances();
        [
            JunctionBranch::new(CapacitorKey::BulkSource(id), self.node_b, self.node_s, bs)
                .with_sidewall(bs_wall),
            JunctionBranch::new(CapacitorKey::BulkDrain(id), self.node_b, self.node_d, bd)
                .with_sidewall(bd_wall),
        ]
    }

    pub(super) fn storage_branches(&self, id: usize) -> impl Iterator<Item = JunctionBranch> {
        self.overlap_capacitors(id)
            .into_iter()
            .chain(self.body_capacitors(id))
    }

    fn storage_at_bias(
        &self,
        id: usize,
        [vbs, vbd]: [f64; 2],
    ) -> impl Iterator<Item = (JunctionBranch, f64)> {
        // The zero-voltage tangent is exact for the three fixed overlaps.
        self.storage_branches(id)
            .zip([0.0, 0.0, 0.0, vbs, vbd])
            .filter(|(branch, _)| branch.active())
    }

    /// Overlaps first, then the physical BS and BD junctions including sidewalls.
    pub(crate) fn ac_capacitances(
        &self,
        body: [f64; 2],
    ) -> impl Iterator<Item = (usize, usize, f64)> {
        self.storage_at_bias(0, body).map(|(branch, voltage)| {
            let (_, c, _) = branch.linearize(voltage, 0.0);
            (branch.p, branch.n, c)
        })
    }

    fn stamp_small_signal(
        &self,
        eq: &mut crate::stamping::ComplexEquationSystem,
        omega: f64,
        channel: &MosfetState,
        body: [f64; 2],
    ) {
        if let Some(diodes) = self.body_diodes() {
            for (diode, voltage) in diodes.into_iter().zip(body) {
                let (_, g) = diode.current_and_slope(voltage);
                eq.stamp_admittance(self.node_b, diode.pin, Complex64::new(g, 0.0));
            }
        }
        for (p, n, c) in self.ac_capacitances(body) {
            eq.stamp_capacitor(p, n, omega * c);
        }
        let (gains, _) = self.stamp_coefficients(channel.vgs, channel.vds, channel.vbs);
        for (row, sign) in [(self.node_d, 1.0), (self.node_s, -1.0)] {
            if row == 0 {
                continue;
            }
            for (col, gain) in gains {
                if col > 0 {
                    eq.add_matrix(row - 1, col - 1, Complex64::new(sign * gain, 0.0));
                }
            }
        }
    }

    fn stamp_linearized(
        &self,
        eq: &mut crate::stamping::EquationSystem,
        channel: &MosfetState,
        body: [f64; 2],
    ) {
        if let Some(diodes) = self.body_diodes() {
            for (diode, voltage) in diodes.into_iter().zip(body) {
                let (current, g) = diode.current_and_slope(voltage);
                eq.stamp_norton(self.node_b, diode.pin, g, g.mul_add(voltage, -current));
            }
        }
        let (gains, equivalent) = self.stamp_coefficients(channel.vgs, channel.vds, channel.vbs);
        for (row, sign) in [(self.node_d, 1.0), (self.node_s, -1.0)] {
            if row == 0 || row > eq.num_nodes {
                continue;
            }
            for (col, gain) in gains {
                if col > 0 && col <= eq.num_nodes {
                    eq.add_matrix(row - 1, col - 1, sign * gain);
                }
            }
            eq.add_rhs(row - 1, -sign * equivalent);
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
        self.stamp_linearized(eq, &MosfetState::zero(), [0.0; 2]);
    }

    fn stamp_operating_point(
        &self,
        eq: &mut crate::stamping::EquationSystem,
        state: &ElementState,
        element_id: usize,
    ) {
        if let Some(bias) = state.mosfet_state(element_id) {
            self.stamp_linearized(eq, bias, state.mosfet_body_bias(element_id, bias));
        } else {
            self.stamp_dc(eq);
        }
    }

    fn stamp_ac(&self, eq: &mut crate::stamping::ComplexEquationSystem, omega: f64) {
        self.stamp_small_signal(eq, omega, &MosfetState::zero(), [0.0; 2]);
    }

    fn stamp_ac_operating_point(
        &self,
        eq: &mut crate::stamping::ComplexEquationSystem,
        omega: f64,
        state: &ElementState,
        element_id: usize,
    ) {
        if let Some(bias) = state.mosfet_state(element_id) {
            self.stamp_small_signal(eq, omega, bias, state.mosfet_body_bias(element_id, bias));
        } else {
            self.stamp_ac(eq, omega);
        }
    }

    fn stamp_transient_operating_point(
        &self,
        eq: &mut crate::stamping::EquationSystem,
        dt: f64,
        accepted: &ElementState,
        bias: &ElementState,
        element_id: usize,
    ) -> crate::Result<()> {
        self.stamp_operating_point(eq, bias, element_id);
        let body = bias
            .mosfet_state(element_id)
            .map_or([0.0; 2], |state| bias.mosfet_body_bias(element_id, state));
        for (branch, voltage) in self.storage_at_bias(element_id, body) {
            branch.stamp(eq, dt, accepted, voltage, 0.0);
        }
        Ok(())
    }

    fn stamp_transient(
        &self,
        eq: &mut crate::stamping::EquationSystem,
        dt: f64,
        state: &ElementState,
    ) {
        self.stamp_linearized(eq, &MosfetState::zero(), [0.0; 2]);
        for branch in self.storage_branches(0).filter(JunctionBranch::active) {
            branch.stamp_euler(eq, dt, state);
        }
    }

    fn stamp_transient_for_element(
        &self,
        eq: &mut crate::stamping::EquationSystem,
        dt: f64,
        state: &ElementState,
        element_id: usize,
    ) {
        self.stamp_operating_point(eq, state, element_id);
        for branch in self
            .storage_branches(element_id)
            .filter(JunctionBranch::active)
        {
            branch.stamp_euler(eq, dt, state);
        }
    }

    fn set_temperature(&mut self, temperature_c: f64) {
        self.model.temperature_c = temperature_c;
    }

    fn get_temperature(&self) -> f64 {
        self.model.temperature_c
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}
