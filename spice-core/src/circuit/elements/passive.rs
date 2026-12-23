use super::*;
use num_complex::Complex64;
use std::any::Any;

pub struct Resistor {
    pub name: String,
    pub node_p: usize,
    pub node_n: usize,
    /// Nominal resistance in ohms at `tnom`, negative for an active load.
    /// Sweeps vary this value.
    pub value: f64,
    /// First- and second-order temperature coefficients, in 1/°C and 1/°C².
    pub tc1: f64,
    pub tc2: f64,
    /// Model reference and device operating temperature in degrees Celsius.
    pub tnom: f64,
    pub temperature_c: f64,
}

impl Resistor {
    pub fn new(name: impl Into<String>, node_p: usize, node_n: usize, value: f64) -> Self {
        Self {
            name: name.into(),
            node_p,
            node_n,
            value,
            tc1: 0.0,
            tc2: 0.0,
            tnom: 27.0,
            temperature_c: 27.0,
        }
    }

    /// Evaluate the model from its nominal value on every trial, so
    /// changing temperature and resistance in either order gives the same R.
    pub fn effective_resistance(&self) -> f64 {
        let delta = self.temperature_c - self.tnom;
        self.value * (1.0 + delta * (self.tc1 + delta * self.tc2))
    }

    /// The temperature may scale the nominal value, but not reverse its sign.
    pub(crate) fn valid_temperature_model(&self) -> bool {
        let resistance = self.effective_resistance();
        self.tnom.is_finite()
            && self.tnom > -273.15
            && self.temperature_c.is_finite()
            && self.temperature_c > -273.15
            && resistance.is_finite()
            && (resistance > 0.0) == (self.value > 0.0)
            // Also false for zero.
            && resistance.recip().is_finite()
    }

    /// Methods that rely on dissipation need this stronger condition.
    pub(crate) fn dissipates(&self) -> bool {
        self.value > 0.0 && self.valid_temperature_model()
    }

    pub(crate) fn validate_resistance(&self) -> Option<String> {
        (!self.valid_temperature_model()).then(|| {
            format!(
                "resistor '{}' of {:?} Ω requires a finite, nonzero resistance of the same sign at {} °C",
                self.name, self.value, self.temperature_c
            )
        })
    }
}

impl Element for Resistor {
    fn element_type(&self) -> ElementType {
        ElementType::Resistor
    }

    fn get_nodes(&self) -> Vec<usize> {
        vec![self.node_p, self.node_n]
    }

    fn get_name(&self) -> &str {
        &self.name
    }

    fn stamp_dc(&self, eq: &mut crate::stamping::EquationSystem) {
        let g = 1.0 / self.effective_resistance();
        let n = eq.num_nodes;

        if self.node_p > 0 && self.node_p <= n {
            let idx_p = self.node_p - 1;
            eq.add_matrix(idx_p, idx_p, g);
        }
        if self.node_n > 0 && self.node_n <= n {
            let idx_n = self.node_n - 1;
            eq.add_matrix(idx_n, idx_n, g);
        }
        if self.node_p > 0 && self.node_n > 0 && self.node_p <= n && self.node_n <= n {
            let idx_p = self.node_p - 1;
            let idx_n = self.node_n - 1;
            eq.add_matrix(idx_p, idx_n, -(g));
            eq.add_matrix(idx_n, idx_p, -(g));
        }
    }

    fn stamp_ac(&self, eq: &mut crate::stamping::ComplexEquationSystem, omega: f64) {
        let g = Complex64::new(1.0 / self.effective_resistance(), 0.0);
        let n = eq.num_nodes;

        if self.node_p > 0 && self.node_p <= n {
            let idx_p = self.node_p - 1;
            eq.add_matrix(idx_p, idx_p, g);
        }
        if self.node_n > 0 && self.node_n <= n {
            let idx_n = self.node_n - 1;
            eq.add_matrix(idx_n, idx_n, g);
        }
        if self.node_p > 0 && self.node_n > 0 && self.node_p <= n && self.node_n <= n {
            let idx_p = self.node_p - 1;
            let idx_n = self.node_n - 1;
            eq.add_matrix(idx_p, idx_n, -(g));
            eq.add_matrix(idx_n, idx_p, -(g));
        }
        let _ = omega;
    }

    fn stamp_transient(
        &self,
        eq: &mut crate::stamping::EquationSystem,
        dt: f64,
        state: &ElementState,
    ) {
        self.stamp_dc(eq);
        let _ = (dt, state);
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn get_temperature(&self) -> f64 {
        self.temperature_c
    }

    fn set_temperature(&mut self, celsius: f64) {
        self.temperature_c = celsius;
    }

    fn get_value(&self) -> f64 {
        self.value
    }

    fn set_value(&mut self, value: f64) {
        self.value = value;
    }
}

#[derive(Debug, Clone)]
pub struct Capacitor {
    pub name: String,
    pub node_p: usize,
    pub node_n: usize,
    pub value: f64,
    /// Instance IC in volts, measured from node_p to node_n.
    pub initial_voltage: Option<f64>,
}

impl Capacitor {
    pub fn new(name: impl Into<String>, node_p: usize, node_n: usize, value: f64) -> Self {
        Self {
            name: name.into(),
            node_p,
            node_n,
            value: value.abs(),
            initial_voltage: None,
        }
    }
}

impl Element for Capacitor {
    fn element_type(&self) -> ElementType {
        ElementType::Capacitor
    }

    fn get_nodes(&self) -> Vec<usize> {
        vec![self.node_p, self.node_n]
    }

    fn get_name(&self) -> &str {
        &self.name
    }

    fn stamp_dc(&self, _eq: &mut crate::stamping::EquationSystem) {}

    fn stamp_ac(&self, eq: &mut crate::stamping::ComplexEquationSystem, omega: f64) {
        eq.stamp_capacitor(self.node_p, self.node_n, omega * self.value);
    }

    fn stamp_transient(
        &self,
        eq: &mut crate::stamping::EquationSystem,
        dt: f64,
        state: &ElementState,
    ) {
        let g = self.value / dt;
        if let Some(v_old) = state.capacitor_voltage_by_node(self.node_p) {
            eq.stamp_capacitor(self.node_p, self.node_n, g, g * v_old);
        }
    }

    fn stamp_transient_for_element(
        &self,
        eq: &mut crate::stamping::EquationSystem,
        dt: f64,
        state: &ElementState,
        element_id: usize,
    ) {
        let Some(v_cap) = state.scalar_slot(ElementStateKey::new(
            element_id,
            ElementStateSlot::CapacitorVoltage,
        )) else {
            return;
        };
        let model =
            state
                .integration
                .capacitor(CapacitorKey::Discrete(element_id), self.value, dt, v_cap);
        eq.stamp_capacitor(self.node_p, self.node_n, model.slope, model.history());
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn get_value(&self) -> f64 {
        self.value
    }

    fn set_value(&mut self, value: f64) {
        self.value = value;
    }
}

#[derive(Debug, Clone)]
pub struct Inductor {
    pub name: String,
    pub node_p: usize,
    pub node_n: usize,
    pub value: f64,
    /// Instance IC in amperes, flowing from node_p to node_n.
    pub initial_current: Option<f64>,
}

impl Inductor {
    pub fn new(name: impl Into<String>, node_p: usize, node_n: usize, value: f64) -> Self {
        Self {
            name: name.into(),
            node_p,
            node_n,
            value: value.abs(),
            initial_current: None,
        }
    }
}

impl Element for Inductor {
    fn element_type(&self) -> ElementType {
        ElementType::Inductor
    }

    fn get_nodes(&self) -> Vec<usize> {
        vec![self.node_p, self.node_n]
    }

    fn get_name(&self) -> &str {
        &self.name
    }

    fn stamp_dc(&self, eq: &mut crate::stamping::EquationSystem) {
        let branch_idx = eq.register_branch_current(&self.name);

        // Nothing drives a current around a coil between GND and 0.
        if self.node_p == self.node_n {
            eq.add_matrix(branch_idx, branch_idx, 1.0);
            return;
        }
        if self.node_p > 0 && self.node_p <= eq.node_unknowns {
            let idx_p = self.node_p - 1;
            eq.add_matrix(idx_p, branch_idx, 1.0);
            eq.add_matrix(branch_idx, idx_p, 1.0);
        }
        if self.node_n > 0 && self.node_n <= eq.node_unknowns {
            let idx_n = self.node_n - 1;
            eq.add_matrix(idx_n, branch_idx, -1.0);
            eq.add_matrix(branch_idx, idx_n, -1.0);
        }
    }

    fn stamp_ac(&self, eq: &mut crate::stamping::ComplexEquationSystem, omega: f64) {
        let branch_idx = eq.register_branch_current(&self.name);
        let impedance = Complex64::new(0.0, omega * self.value);

        if self.node_p > 0 && self.node_p <= eq.node_unknowns {
            let idx_p = self.node_p - 1;
            eq.add_matrix(idx_p, branch_idx, Complex64::new(1.0, 0.0));
            eq.add_matrix(branch_idx, idx_p, Complex64::new(1.0, 0.0));
        }
        if self.node_n > 0 && self.node_n <= eq.node_unknowns {
            let idx_n = self.node_n - 1;
            eq.add_matrix(idx_n, branch_idx, Complex64::new(-1.0, 0.0));
            eq.add_matrix(branch_idx, idx_n, Complex64::new(-1.0, 0.0));
        }
        eq.add_matrix(branch_idx, branch_idx, -impedance);
    }

    fn stamp_transient(
        &self,
        eq: &mut crate::stamping::EquationSystem,
        dt: f64,
        state: &ElementState,
    ) {
        let branch_idx = eq.register_branch_current(&self.name);
        let l_over_dt = self.value.max(1e-30) / dt.max(1e-30);
        let i_old = state.inductor_current_by_node(self.node_p).unwrap_or(0.0);

        if self.node_p > 0 && self.node_p <= eq.node_unknowns {
            let idx_p = self.node_p - 1;
            eq.add_matrix(idx_p, branch_idx, 1.0);
            eq.add_matrix(branch_idx, idx_p, 1.0);
        }
        if self.node_n > 0 && self.node_n <= eq.node_unknowns {
            let idx_n = self.node_n - 1;
            eq.add_matrix(idx_n, branch_idx, -1.0);
            eq.add_matrix(branch_idx, idx_n, -1.0);
        }
        eq.add_matrix(branch_idx, branch_idx, -l_over_dt);
        eq.add_rhs(branch_idx, -l_over_dt * i_old);
    }

    fn stamp_transient_for_element(
        &self,
        eq: &mut crate::stamping::EquationSystem,
        dt: f64,
        state: &ElementState,
        element_id: usize,
    ) {
        let branch_idx = eq.register_branch_current(&self.name);
        let i_old = state
            .scalar_slot(ElementStateKey::new(
                element_id,
                ElementStateSlot::InductorCurrent,
            ))
            .unwrap_or(0.0);

        if self.node_p > 0 && self.node_p <= eq.node_unknowns {
            let idx_p = self.node_p - 1;
            eq.add_matrix(idx_p, branch_idx, 1.0);
            eq.add_matrix(branch_idx, idx_p, 1.0);
        }
        if self.node_n > 0 && self.node_n <= eq.node_unknowns {
            let idx_n = self.node_n - 1;
            eq.add_matrix(idx_n, branch_idx, -1.0);
            eq.add_matrix(branch_idx, idx_n, -1.0);
        }
        let model = state
            .integration
            .inductor(&self.name, self.value, dt, i_old, false);
        eq.add_matrix(branch_idx, branch_idx, -model.slope);
        eq.add_rhs(branch_idx, -model.history());
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn get_value(&self) -> f64 {
        self.value
    }

    fn set_value(&mut self, value: f64) {
        self.value = value;
    }
}
