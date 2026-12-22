mod breakdown;
mod storage;

use breakdown::Breakdown;

use super::depletion::JunctionCapacitance;
use super::*;
use num_complex::Complex64;
use std::any::Any;

pub struct Diode {
    pub name: String,
    pub node_p: usize,
    pub node_n: usize,
    /// Saturation current at the model's nominal temperature.
    pub is: f64,
    /// Thermal voltage at the model's nominal temperature.
    pub vt: f64,
    pub n: f64,
    pub rs: f64,
    /// Reverse breakdown voltage magnitude in volts. Disabled by default.
    pub bv: Option<f64>,
    /// Nominal reverse breakdown current in amperes. Defaults to 1 mA.
    pub ibv: f64,
    /// Reverse emission coefficient. Defaults to the forward coefficient N.
    pub nbv: Option<f64>,
    /// Zero-bias depletion capacitance (F) and junction potential (V).
    pub cjo: f64,
    pub vj: f64,
    /// Grading coefficient and forward continuation fraction.
    pub m: f64,
    pub fc: f64,
    /// Diffusion transit time in seconds.
    pub tt: f64,
    /// Model reference temperature in degrees Celsius (TNOM).
    pub tnom: f64,
    /// Activation energy in eV (EG) and saturation current exponent (XTI).
    pub eg: f64,
    pub xti: f64,
    temperature_c: f64,
}

impl Diode {
    pub fn new(name: impl Into<String>, node_p: usize, node_n: usize) -> Self {
        Self::with_params(name, node_p, node_n, IS, VT, N, 0.0)
    }

    pub fn with_params(
        name: impl Into<String>,
        node_p: usize,
        node_n: usize,
        is: f64,
        vt: f64,
        n: f64,
        rs: f64,
    ) -> Self {
        Self {
            name: name.into(),
            node_p,
            node_n,
            is,
            vt,
            n,
            rs: rs.max(0.0),
            bv: None,
            ibv: 1e-3,
            nbv: None,
            cjo: 0.0,
            vj: 1.0,
            m: 0.5,
            fc: 0.5,
            tt: 0.0,
            tnom: 27.0,
            eg: 1.11,
            xti: 3.0,
            temperature_c: 27.0,
        }
    }

    /// Scale the nominal model, never a previous sweep sample. For the Kelvin
    /// ratio r = T/Tnom, VT scales as r and IS scales as
    /// r^(XTI/N) * exp(EG * (1 - 1/r) / (N * VTnom)).
    fn junction_parameters(&self) -> (f64, f64) {
        if self.temperature_c == self.tnom {
            return (self.is, self.n * self.vt);
        }
        let ratio = (self.temperature_c + 273.15) / (self.tnom + 273.15);
        let log_scale =
            (self.xti * ratio.ln() + self.eg * (1.0 - ratio.recip()) / self.vt) / self.n;
        (self.is * log_scale.exp(), self.n * self.vt * ratio)
    }

    pub(crate) fn has_storage(&self) -> bool {
        self.cjo != 0.0 || self.tt != 0.0
    }

    fn depletion(&self) -> JunctionCapacitance {
        JunctionCapacitance {
            zero_bias: self.cjo,
            potential: self.vj,
            grading: self.m,
            fc: self.fc,
            polarity: 1.0,
        }
        .at_temperature(self.tnom, self.temperature_c)
    }

    pub(crate) fn valid_temperature_model(&self) -> bool {
        let (is, nvt) = self.junction_parameters();
        self.tnom.is_finite()
            && self.tnom > -273.15
            && self.eg.is_finite()
            && self.eg >= 0.0
            && self.xti.is_finite()
            && self.vj.is_finite()
            && self.vj > 0.0
            && self.cjo.is_finite()
            && self.cjo >= 0.0
            && self.tt.is_finite()
            && self.tt >= 0.0
            && self.depletion().valid()
            && nvt.is_finite()
            && nvt > 0.0
            && is.is_finite()
            && (is > 0.0 || self.is == 0.0)
            && (self.bv.is_none() || self.breakdown((is, nvt)).is_some())
    }

    pub fn shockley(&self, vd: f64) -> (f64, f64) {
        let (_, id, gj) = self.junction_solution(vd);
        if self.rs <= 0.0 {
            (id, gj)
        } else {
            (id, gj / (1.0 + self.rs * gj).max(1e-18))
        }
    }

    /// Terminal d²I/dV² and d³I/dV³. Differentiate V = Vj + Rs I(Vj)
    /// implicitly with dVj/dV = a = 1/(1+Rs gj). This also covers Rs=0.
    pub(crate) fn current_derivatives(&self, vd: f64) -> (f64, f64) {
        let (vj, _, gj) = self.junction_solution(vd);
        let nvt = self.signed_scale(vj);
        let a = (1.0 + self.rs * gj).recip();
        let second = gj * a.powi(3) / nvt;
        let third = second * a * (3.0 * a - 2.0) / nvt;
        (second, third)
    }

    fn intrinsic(vj: f64, (is, nvt): (f64, f64), reverse: Option<Breakdown>) -> (f64, f64) {
        if let Some(b) = reverse.filter(|b| vj < -b.knee) {
            let x = (-vj - b.knee) / b.scale;
            let magnitude = if x > 700. {
                (is.ln() + x).exp()
            } else {
                is * x.exp()
            };
            return (-magnitude, magnitude / b.scale);
        }
        junction::current_and_slope(vj, is, nvt)
    }

    fn initial_bias(&self) -> f64 {
        let (is, nvt) = self.junction_parameters();
        junction::initial_bias(is, nvt)
    }

    pub(crate) fn limit_bias(&self, raw: f64, old: Option<&DiodeState>) -> f64 {
        // Once Rs dominates the dynamic resistance, the terminal slope
        // cannot grow by more than a factor of two. Allow the full drop.
        if old.is_some_and(|d| self.rs * d.conductance >= 0.5) {
            return raw;
        }
        let (is, nvt) = self.junction_parameters();
        let previous = old.map_or_else(|| junction::initial_bias(is, nvt), |d| d.voltage);
        if let Some(b) = self.breakdown((is, nvt)).filter(|b| raw < -b.knee) {
            let excess = -raw - b.knee;
            let limited = junction::limit_forward(excess, -previous - b.knee, is, b.scale);
            return if limited == excess {
                raw
            } else {
                -b.knee - limited
            };
        }
        junction::limit_forward(raw, previous, is, nvt)
    }

    // ln(1 + drive/(Rs * IS * factor)), also for a ratio that overflows.
    fn forward_bound(&self, drive: f64, is: f64, nvt: f64, factor: f64) -> f64 {
        let ratio = drive / (self.rs * is * factor);
        if ratio.is_finite() {
            nvt * ratio.ln_1p()
        } else {
            nvt * (drive.ln() - self.rs.ln() - is.ln() - factor.ln())
        }
    }

    /// Retain the junction voltage itself. Reconstructing it as Vd - Rs*I
    /// loses precision when the series resistor drops most of the voltage.
    fn junction_solution(&self, vd: f64) -> (f64, f64, f64) {
        let (is, nvt) = self.junction_parameters();
        let reverse = self.breakdown((is, nvt));
        let junction = |v| Self::intrinsic(v, (is, nvt), reverse);
        if self.rs <= 0.0 {
            let (id, gj) = junction(vd);
            return (vd, id, gj);
        }

        // For forward bias, Vj ≤ Vd and I ≤ Vd/Rs. Inverting Shockley at
        // that current gives a tight upper bound for the first Newton step,
        // including when most of the terminal voltage drops across Rs.
        let mut vj = if vd > 0.0 {
            vd.min(self.forward_bound(vd, is, nvt, 1.0))
        } else if let Some(b) = reverse.filter(|b| vd < -b.knee) {
            b.lower_bound(vd, self.rs, is, 1.)
        } else {
            0.0
        };
        for _ in 0..40 {
            let (id, gd) = junction(vj);
            let residual = vj + self.rs * id - vd;
            let derivative = 1.0 + self.rs * gd;
            let delta = residual / derivative.max(1e-18);
            vj -= delta;
            if delta.abs() < 1e-12 {
                break;
            }
        }

        let (id, gj) = junction(vj);
        (vj, id, gj)
    }

    /// Parallel intrinsic conductance and differential capacitance at
    /// terminal bias Vd. The series resistance is outside this junction.
    pub(crate) fn small_signal_junction(&self, vd: f64) -> (f64, f64) {
        let (vj, _, gj) = self.junction_solution(vd);
        let (_, cj) = self.depletion().charge_and_slope(vj);
        (gj, cj + self.tt * gj)
    }

    /// Stored charge and dQ/dVj at the intrinsic junction, behind Rs.
    pub(crate) fn storage_charge(&self, vj: f64) -> (f64, f64) {
        let (charge, capacitance) = self.depletion().charge_and_slope(vj);
        if self.tt == 0.0 {
            return (charge, capacitance);
        }
        let params = self.junction_parameters();
        let (current, conductance) = Self::intrinsic(vj, params, self.breakdown(params));
        (
            self.tt.mul_add(current, charge),
            self.tt.mul_add(conductance, capacitance),
        )
    }

    /// Intrinsic current and charge derivatives for harmonic forcing.
    pub(crate) fn storage_derivatives(&self, vd: f64) -> Option<[(f64, f64); 2]> {
        let (vj, _, gj) = self.junction_solution(vd);
        let nvt = self.signed_scale(vj);
        let (q2, q3) = self.depletion().derivatives(vj)?;
        let i2 = gj / nvt;
        let i3 = i2 / nvt;
        Some([(i2, i3), (q2 + self.tt * i2, q3 + self.tt * i3)])
    }

    fn stamp_conductance(
        &self,
        eq: &mut crate::stamping::ComplexEquationSystem,
        vd: f64,
        omega: f64,
    ) {
        let y = if self.has_storage() {
            let (g, c) = self.small_signal_junction(vd);
            let junction = Complex64::new(g, omega * c);
            // The full AC assembler keeps a separate private junction when
            // Rs > 0. An individual element stamp has only its terminals.
            if self.rs == 0.0 {
                junction
            } else {
                junction / (1.0 + self.rs * junction)
            }
        } else {
            Complex64::new(self.shockley(vd).1, 0.0)
        };
        eq.stamp_admittance(self.node_p, self.node_n, y);
    }

    fn stamp_linearized(&self, eq: &mut crate::stamping::EquationSystem, vd: f64) {
        let n = eq.num_nodes;
        let (id, gd) = self.shockley(vd);

        if self.node_p > 0 && self.node_p <= n {
            let idx_p = self.node_p - 1;
            eq.add_matrix(idx_p, idx_p, gd);
        }
        if self.node_n > 0 && self.node_n <= n {
            let idx_n = self.node_n - 1;
            eq.add_matrix(idx_n, idx_n, gd);
        }
        if self.node_p > 0 && self.node_n > 0 && self.node_p <= n && self.node_n <= n {
            let idx_p = self.node_p - 1;
            let idx_n = self.node_n - 1;
            eq.add_matrix(idx_p, idx_n, -(gd));
            eq.add_matrix(idx_n, idx_p, -(gd));
        }

        let i_eq = id - gd * vd;
        if self.node_p > 0 && self.node_p <= n {
            let idx_p = self.node_p - 1;
            eq.add_rhs(idx_p, -i_eq);
        }
        if self.node_n > 0 && self.node_n <= n {
            let idx_n = self.node_n - 1;
            eq.add_rhs(idx_n, i_eq);
        }
    }
}

impl Element for Diode {
    fn element_type(&self) -> ElementType {
        ElementType::Diode
    }

    fn get_nodes(&self) -> Vec<usize> {
        vec![self.node_p, self.node_n]
    }

    fn get_name(&self) -> &str {
        &self.name
    }

    fn stamp_dc(&self, eq: &mut crate::stamping::EquationSystem) {
        self.stamp_linearized(eq, self.initial_bias());
    }

    fn stamp_operating_point(
        &self,
        eq: &mut crate::stamping::EquationSystem,
        state: &ElementState,
        element_id: usize,
    ) {
        let vd = state
            .diode_state(element_id)
            .map(|s| s.voltage)
            .unwrap_or_else(|| self.initial_bias());
        self.stamp_linearized(eq, vd);
    }

    fn stamp_ac(&self, eq: &mut crate::stamping::ComplexEquationSystem, omega: f64) {
        self.stamp_conductance(eq, self.initial_bias(), omega);
    }

    fn stamp_ac_operating_point(
        &self,
        eq: &mut crate::stamping::ComplexEquationSystem,
        omega: f64,
        state: &ElementState,
        element_id: usize,
    ) {
        let vd = state
            .diode_state(element_id)
            .map_or_else(|| self.initial_bias(), |s| s.voltage);
        self.stamp_conductance(eq, vd, omega);
    }

    fn get_temperature(&self) -> f64 {
        self.temperature_c
    }

    fn set_temperature(&mut self, temperature_c: f64) {
        self.temperature_c = temperature_c;
    }

    fn stamp_transient_operating_point(
        &self,
        eq: &mut crate::stamping::EquationSystem,
        dt: f64,
        accepted: &ElementState,
        bias: &ElementState,
        element_id: usize,
    ) -> crate::Result<()> {
        if self.has_storage() {
            let vd = bias.diode_state(element_id).map_or(0.0, |s| s.voltage);
            self.stamp_storage(eq, dt, accepted, element_id, vd)
        } else {
            self.stamp_operating_point(eq, bias, element_id);
            Ok(())
        }
    }

    fn stamp_transient(
        &self,
        eq: &mut crate::stamping::EquationSystem,
        dt: f64,
        state: &ElementState,
    ) {
        if !self.has_storage() {
            return self.stamp_linearized(eq, self.initial_bias());
        }
        let voltage = |node| state.node_voltages.get(&node).copied().unwrap_or_default();
        self.stamp_euler(eq, dt, voltage(self.node_p) - voltage(self.node_n));
    }

    fn stamp_transient_for_element(
        &self,
        eq: &mut crate::stamping::EquationSystem,
        dt: f64,
        state: &ElementState,
        element_id: usize,
    ) {
        if !self.has_storage() {
            return self.stamp_operating_point(eq, state, element_id);
        }
        let vd = state.diode_state(element_id).map_or(0.0, |s| s.voltage);
        self.stamp_euler(eq, dt, vd);
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::Diode;

    #[test]
    fn intrinsic_charge_includes_transit_time_without_a_second_series_drop() {
        let mut diode = Diode::with_params("D1", 1, 0, 1e-6, 0.025, 2., 5e3);
        diode.cjo = 8e-12;
        diode.m = 0.;
        diode.tt = 1e-6;
        // Vj = nVT ln(2) gives Ij = 1 µA and gj = 40 µS for any Rs.
        let vj = 0.05 * std::f64::consts::LN_2;
        let (q, c) = diode.storage_charge(vj);
        assert!((q - (8e-12 * vj + 1e-12)).abs() < 1e-25);
        assert!((c - 48e-12).abs() < 1e-24);
    }
}
