//! Stored charge of a graded p-n junction. Work in forward-positive
//! junction coordinates and return signed terminal charge for either polarity.

use super::{bjt::DiffusionCharge, CapacitorKey, ElementState};
use crate::stamping::EquationSystem;

/// Forward voltage above which a junction can hold a relevant diffusion
/// charge. A junction with N = 1 carries about 50 times its saturation
/// current there at room temperature.
pub(super) const CONDUCTING: f64 = 0.1;

// A composite junction stores the sum of both charges in one history.
// Only the BJT diffusion term may depend on a second voltage.
#[derive(Clone, Copy)]
enum AdditionalCharge {
    Diffusion(DiffusionCharge),
    Sidewall(JunctionCapacitance),
}

/// Physical terminals of a device capacitor and its storage history. Orientation stays
/// fixed when a channel reverses or a transistor switches operating regions.
pub(crate) struct JunctionBranch {
    pub key: CapacitorKey,
    pub p: usize,
    pub n: usize,
    model: JunctionCapacitance,
    extra: Option<AdditionalCharge>,
}

impl JunctionBranch {
    pub fn new(key: CapacitorKey, p: usize, n: usize, model: JunctionCapacitance) -> Self {
        Self {
            key,
            p,
            n,
            model,
            extra: None,
        }
    }

    pub(super) fn set_diffusion(&mut self, diffusion: Option<DiffusionCharge>) {
        self.extra = diffusion.map(AdditionalCharge::Diffusion);
    }

    pub(super) fn with_sidewall(mut self, sidewall: JunctionCapacitance) -> Self {
        if sidewall.zero_bias != 0.0 {
            self.extra = Some(AdditionalCharge::Sidewall(sidewall));
        }
        self
    }

    /// With zero grading the junction law reduces to Q = C V at every
    /// bias. Fixed capacitors use the same integration and startup history.
    pub(super) fn constant(key: CapacitorKey, p: usize, n: usize, capacitance: f64) -> Self {
        Self::new(
            key,
            p,
            n,
            JunctionCapacitance {
                zero_bias: capacitance,
                grading: 0.0,
                potential: 1.0,
                fc: 0.5,
                polarity: 1.0,
            },
        )
    }

    pub fn active(&self) -> bool {
        self.p != self.n && (self.model.zero_bias != 0.0 || self.extra.is_some())
    }

    /// Total charge and its two partial derivatives. Only forward BJT
    /// diffusion has a second control voltage. It shares one history with
    /// depletion, including during a rejected Newton step.
    pub(crate) fn linearize(&self, voltage: f64, control: f64) -> (f64, f64, f64) {
        let (q, c) = self.model.charge_and_slope(voltage);
        match self.extra {
            Some(AdditionalCharge::Diffusion(diffusion)) => {
                let (qd, cd, cross) = diffusion.linearize(voltage, control, self.model.polarity);
                (q + qd, c + cd, cross)
            }
            Some(AdditionalCharge::Sidewall(sidewall)) => {
                let (qs, cs) = sidewall.charge_and_slope(voltage);
                (q + qs, c + cs, 0.0)
            }
            None => (q, c, 0.0),
        }
    }

    pub fn depletion_derivatives(&self, voltage: f64) -> Option<(f64, f64)> {
        let (second, third) = self.model.derivatives(voltage)?;
        if let Some(AdditionalCharge::Sidewall(sidewall)) = self.extra {
            let (s2, s3) = sidewall.derivatives(voltage)?;
            Some((second + s2, third + s3))
        } else {
            Some((second, third))
        }
    }

    pub fn voltage(&self, state: &ElementState) -> f64 {
        let value = |node| state.node_voltages.get(&node).copied().unwrap_or_default();
        value(self.p) - value(self.n)
    }

    pub(crate) fn control_node(&self) -> Option<usize> {
        match self.extra {
            Some(AdditionalCharge::Diffusion(diffusion)) => Some(diffusion.collector),
            _ => None,
        }
    }

    fn control_voltage(&self, state: &ElementState) -> f64 {
        self.control_node().map_or(0.0, |collector| {
            let value = |node| state.node_voltages.get(&node).copied().unwrap_or_default();
            value(self.p) - value(collector)
        })
    }

    // I(p→n) = g V(p,n) + gm V(p,c) − history. The collector voltage
    // controls this branch but does not receive its displacement current.
    fn stamp_companion(&self, eq: &mut EquationSystem, g: f64, gm: f64, history: f64) {
        eq.stamp_capacitor(self.p, self.n, g, history);
        if gm == 0.0 {
            return;
        }
        if let Some(collector) = self.control_node() {
            for (row, sign) in [(self.p, 1.), (self.n, -1.)] {
                if row == 0 {
                    continue;
                }
                if self.p > 0 {
                    eq.add_matrix(row - 1, self.p - 1, sign * gm);
                }
                if collector > 0 {
                    eq.add_matrix(row - 1, collector - 1, -sign * gm);
                }
            }
        }
    }

    pub(super) fn stamp(
        &self,
        eq: &mut EquationSystem,
        dt: f64,
        accepted: &ElementState,
        voltage: f64,
        control: f64,
    ) {
        let (g, gm, history) = accepted.integration.charge_stamp(
            self.key,
            dt,
            voltage,
            control,
            self.linearize(voltage, control),
        );
        self.stamp_companion(eq, g, gm, history);
    }

    // The legacy unindexed element API has only previous terminal voltages.
    pub fn stamp_euler(&self, eq: &mut EquationSystem, dt: f64, state: &ElementState) {
        let voltage = self.voltage(state);
        let control = self.control_voltage(state);
        let (_, c, cross) = self.linearize(voltage, control);
        let g = c / dt;
        let gm = cross / dt;
        self.stamp_companion(eq, g, gm, g.mul_add(voltage, gm * control));
    }

    /// Return the charge, the voltage and the capacitance at an accepted bias.
    pub fn stored(&self, state: &ElementState) -> (f64, f64, f64) {
        let voltage = self.voltage(state);
        let (charge, capacitance, _) = self.linearize(voltage, self.control_voltage(state));
        (charge, voltage, capacitance)
    }

    pub fn accept(&self, state: &mut ElementState, dt: f64) {
        let voltage = self.voltage(state);
        let (charge, _, _) = self.linearize(voltage, self.control_voltage(state));
        let conducting = matches!(self.extra, Some(AdditionalCharge::Diffusion(_)))
            && self.model.polarity * voltage > CONDUCTING;
        state
            .integration
            .accept_charge(self.key, dt, charge, conducting);
    }
}

#[derive(Clone, Copy)]
pub(crate) struct JunctionCapacitance {
    pub zero_bias: f64,
    pub potential: f64,
    pub grading: f64,
    pub fc: f64,
    pub polarity: f64,
}

impl JunctionCapacitance {
    /// Default SPICE silicon depletion temperature model. Refer the nominal
    /// potential and capacitance to 300.15 K, then scale to the actual bias
    /// temperature. Always start from the user-specified nominal values.
    pub fn at_temperature(mut self, nominal_c: f64, temperature_c: f64) -> Self {
        if nominal_c == temperature_c || self.zero_bias == 0.0 || self.grading == 0.0 {
            return self;
        }
        const REF: f64 = 300.15;
        let nominal = nominal_c + 273.15;
        let t = temperature_c + 273.15;
        let correction = |k: f64| {
            let gap = 1.16 - 7.02e-4 * k * k / (k + 1108.0);
            let ratio = k / REF;
            gap - ratio * (1.1150877 + 3.0 * super::VT * ratio.ln())
        };
        let reference = (self.potential - correction(nominal)) * REF / nominal;
        let potential = reference * (t / REF) + correction(t);
        // Scale both correction factors by the reference potential before
        // taking their ratio to avoid division by a nearly zero potential.
        let factor =
            |k, v| reference + self.grading * (4e-4 * (k - REF) * reference - (v - reference));
        self.zero_bias *= factor(t, potential) / factor(nominal, self.potential);
        self.potential = potential;
        self
    }

    pub fn valid(&self) -> bool {
        self.zero_bias.is_finite()
            && self.zero_bias >= 0.0
            && self.potential.is_finite()
            && self.potential > 0.0
            && (0.0..=1.0).contains(&self.grading)
            && (0.0..1.0).contains(&self.fc)
    }

    /// Charge Q(V) and dQ/dV. Above FC * VJ, continue C(V) along its
    /// tangent so neither capacitance nor its slope jumps at the join.
    pub fn charge_and_slope(&self, voltage: f64) -> (f64, f64) {
        let c0 = self.zero_bias;
        let m = self.grading;
        if c0 == 0.0 || m == 0.0 {
            return (c0 * voltage, c0);
        }
        let v = self.polarity * voltage;
        let join = self.fc * self.potential;
        let x = (v / self.potential).min(self.fc);
        let log = (-x).ln_1p();
        // expm1 keeps the integral accurate near zero bias and near m=1.
        let integral = if m == 1.0 {
            -log
        } else {
            -((1.0 - m) * log).exp_m1() / (1.0 - m)
        };
        let q = c0 * self.potential * integral;
        let c = c0 * (-m * log).exp();
        if v <= join {
            return (self.polarity * q, c);
        }
        let delta = v - join;
        let rise = m * delta / (self.potential * (1.0 - self.fc));
        (
            self.polarity * (q + c * delta * (1.0 + 0.5 * rise)),
            c * (1.0 + rise),
        )
    }

    /// Second and third charge derivatives for weak-signal distortion.
    /// At the continuation point the third derivative is discontinuous.
    pub fn derivatives(&self, voltage: f64) -> Option<(f64, f64)> {
        let m = self.grading;
        if self.zero_bias == 0.0 || m == 0.0 {
            return Some((0.0, 0.0));
        }
        let v = voltage * self.polarity;
        let join = self.fc * self.potential;
        if (v - join).abs() <= 8.0 * f64::EPSILON * self.potential {
            return None;
        }
        let x = (v / self.potential).min(self.fc);
        let gap = self.potential * (1.0 - x);
        let c = self.zero_bias * (1.0 - x).powf(-m);
        let d2 = m * c / gap;
        let d3 = if v > join { 0.0 } else { (1.0 + m) * d2 / gap };
        Some((self.polarity * d2, d3))
    }
}
