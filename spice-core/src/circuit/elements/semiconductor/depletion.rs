//! Stored charge of a graded p-n junction. Work in forward-positive
//! junction coordinates and return signed terminal charge for either polarity.

use super::{bjt::DiffusionCharge, CapacitorKey, ElementState};
use crate::stamping::EquationSystem;

/// Physical junction terminals and their storage history. Orientation stays
/// fixed when a channel reverses or a transistor switches operating regions.
pub(crate) struct JunctionBranch {
    pub key: CapacitorKey,
    pub p: usize,
    pub n: usize,
    model: JunctionCapacitance,
    pub(super) diffusion: Option<DiffusionCharge>,
}

impl JunctionBranch {
    pub fn new(key: CapacitorKey, p: usize, n: usize, model: JunctionCapacitance) -> Self {
        Self {
            key,
            p,
            n,
            model,
            diffusion: None,
        }
    }

    pub fn active(&self) -> bool {
        self.p != self.n && (self.model.zero_bias != 0.0 || self.diffusion.is_some())
    }

    /// Both terms share the same physical terminals and integration history.
    pub fn charge_and_slope(&self, voltage: f64) -> (f64, f64) {
        let (q, c) = self.model.charge_and_slope(voltage);
        if let Some(diffusion) = self.diffusion {
            let (qd, cd) = diffusion.charge_and_slope(voltage, self.model.polarity);
            (q + qd, c + cd)
        } else {
            (q, c)
        }
    }

    pub fn derivatives(&self, voltage: f64) -> Option<(f64, f64)> {
        let (second, third) = self.model.derivatives(voltage)?;
        if let Some(diffusion) = self.diffusion {
            let (d2, d3) = diffusion.derivatives(voltage, self.model.polarity);
            Some((second + d2, third + d3))
        } else {
            Some((second, third))
        }
    }

    pub fn voltage(&self, state: &ElementState) -> f64 {
        let value = |node| state.node_voltages.get(&node).copied().unwrap_or_default();
        value(self.p) - value(self.n)
    }

    pub fn stamp(&self, eq: &mut EquationSystem, dt: f64, accepted: &ElementState, voltage: f64) {
        let (g, history) = accepted.integration.charge_stamp(
            self.key,
            dt,
            voltage,
            self.charge_and_slope(voltage),
        );
        eq.stamp_capacitor(self.p, self.n, g, history);
    }

    // The legacy unindexed element API has only previous terminal voltages.
    pub fn stamp_euler(&self, eq: &mut EquationSystem, dt: f64, state: &ElementState) {
        let voltage = self.voltage(state);
        let g = self.charge_and_slope(voltage).1 / dt;
        eq.stamp_capacitor(self.p, self.n, g, g * voltage);
    }

    pub fn accept(&self, state: &mut ElementState, dt: f64) {
        let (charge, _) = self.charge_and_slope(self.voltage(state));
        state.integration.accept_charge(self.key, dt, charge);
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
