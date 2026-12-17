use super::*;
use num_complex::Complex64;
use std::any::Any;

const MAX_EXPONENT: f64 = 80.0;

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

    pub(crate) fn valid_temperature_model(&self) -> bool {
        let (is, nvt) = self.junction_parameters();
        self.tnom.is_finite()
            && self.tnom > -273.15
            && self.eg.is_finite()
            && self.eg >= 0.0
            && self.xti.is_finite()
            && nvt.is_finite()
            && nvt > 0.0
            && is.is_finite()
            && (is > 0.0 || self.is == 0.0)
    }

    pub fn shockley(&self, vd: f64) -> (f64, f64) {
        let (id, gj) = self.junction_solution(vd);
        if self.rs <= 0.0 {
            (id, gj)
        } else {
            (id, gj / (1.0 + self.rs * gj).max(1e-18))
        }
    }

    /// Terminal d²I/dV² and d³I/dV³. Differentiate V = Vj + Rs I(Vj)
    /// implicitly with dVj/dV = a = 1/(1+Rs gj). This also covers Rs=0.
    pub(crate) fn current_derivatives(&self, vd: f64) -> (f64, f64) {
        let (_, nvt) = self.junction_parameters();
        let (_, gj) = self.junction_solution(vd);
        let a = (1.0 + self.rs * gj).recip();
        let second = gj * a.powi(3) / nvt;
        let third = second * a * (3.0 * a - 2.0) / nvt;
        (second, third)
    }

    fn junction_solution(&self, vd: f64) -> (f64, f64) {
        let (is, nvt) = self.junction_parameters();
        let junction = |voltage: f64| {
            let exp_vdt = (voltage / nvt).clamp(-MAX_EXPONENT, MAX_EXPONENT).exp();
            (is * (exp_vdt - 1.0), is * exp_vdt / nvt)
        };
        if self.rs <= 0.0 {
            return junction(vd);
        }

        // For forward bias, Vj ≤ Vd and I ≤ Vd/Rs. Inverting Shockley at
        // that current gives a tight upper bound for the first Newton step,
        // including when most of the terminal voltage drops across Rs.
        let mut vj = if vd > 0.0 {
            vd.min(nvt * (vd / (self.rs * is)).ln_1p())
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

        junction(vj)
    }

    fn stamp_conductance(&self, eq: &mut crate::stamping::ComplexEquationSystem, vd: f64) {
        let n = eq.num_nodes;
        let (_, gd) = self.shockley(vd);
        let yd = Complex64::new(gd, 0.0);

        if self.node_p > 0 && self.node_p <= n {
            let idx_p = self.node_p - 1;
            eq.add_matrix(idx_p, idx_p, yd);
        }
        if self.node_n > 0 && self.node_n <= n {
            let idx_n = self.node_n - 1;
            eq.add_matrix(idx_n, idx_n, yd);
        }
        if self.node_p > 0 && self.node_n > 0 && self.node_p <= n && self.node_n <= n {
            let idx_p = self.node_p - 1;
            let idx_n = self.node_n - 1;
            eq.add_matrix(idx_p, idx_n, -(yd));
            eq.add_matrix(idx_n, idx_p, -(yd));
        }
    }

    fn stamp_linearized(&self, eq: &mut crate::stamping::EquationSystem, vd: f64) {
        // Limit trial voltages at the junction exponent bound. A fixed
        // terminal cap would corrupt the bias for large N or Rs.
        let (is, nvt) = self.junction_parameters();
        let vd = vd.min(MAX_EXPONENT * nvt + self.rs * is * MAX_EXPONENT.exp_m1());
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
        self.stamp_linearized(eq, 0.7);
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
            .unwrap_or(0.7);
        self.stamp_linearized(eq, vd);
    }

    fn stamp_ac(&self, eq: &mut crate::stamping::ComplexEquationSystem, _omega: f64) {
        self.stamp_conductance(eq, 0.7);
    }

    fn stamp_ac_operating_point(
        &self,
        eq: &mut crate::stamping::ComplexEquationSystem,
        _omega: f64,
        state: &ElementState,
        element_id: usize,
    ) {
        let vd = state.diode_state(element_id).map_or(0.7, |s| s.voltage);
        self.stamp_conductance(eq, vd);
    }

    fn get_temperature(&self) -> f64 {
        self.temperature_c
    }

    fn set_temperature(&mut self, temperature_c: f64) {
        self.temperature_c = temperature_c;
    }

    fn stamp_transient(
        &self,
        eq: &mut crate::stamping::EquationSystem,
        dt: f64,
        _state: &ElementState,
    ) {
        self.stamp_linearized(eq, 0.7);
        let _ = dt;
    }

    fn stamp_transient_for_element(
        &self,
        eq: &mut crate::stamping::EquationSystem,
        dt: f64,
        state: &ElementState,
        element_id: usize,
    ) {
        let vd = state
            .diode_state(element_id)
            .map(|s| s.voltage)
            .unwrap_or(0.7);
        self.stamp_linearized(eq, vd);
        let _ = dt;
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}
