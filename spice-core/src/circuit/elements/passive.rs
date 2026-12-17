use super::*;
use num_complex::Complex64;
use std::any::Any;

pub struct Resistor {
    pub name: String,
    pub node_p: usize,
    pub node_n: usize,
    pub value: f64,
}

impl Resistor {
    pub fn new(name: impl Into<String>, node_p: usize, node_n: usize, value: f64) -> Self {
        Self {
            name: name.into(),
            node_p,
            node_n,
            value: value.abs(),
        }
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
        let g = 1.0 / self.value;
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
        let g = Complex64::new(1.0 / self.value, 0.0);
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
}

impl Capacitor {
    pub fn new(name: impl Into<String>, node_p: usize, node_n: usize, value: f64) -> Self {
        Self {
            name: name.into(),
            node_p,
            node_n,
            value: value.abs(),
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
        let c = Complex64::new(0.0, omega * self.value);
        let n = eq.num_nodes;

        if self.node_p > 0 && self.node_p <= n {
            let idx_p = self.node_p - 1;
            eq.add_matrix(idx_p, idx_p, c);
        }
        if self.node_n > 0 && self.node_n <= n {
            let idx_n = self.node_n - 1;
            eq.add_matrix(idx_n, idx_n, c);
        }
        if self.node_p > 0 && self.node_n > 0 && self.node_p <= n && self.node_n <= n {
            let idx_p = self.node_p - 1;
            let idx_n = self.node_n - 1;
            eq.add_matrix(idx_p, idx_n, -(c));
            eq.add_matrix(idx_n, idx_p, -(c));
        }
    }

    fn stamp_transient(
        &self,
        eq: &mut crate::stamping::EquationSystem,
        dt: f64,
        state: &ElementState,
    ) {
        let n = eq.num_nodes;
        let g_eq = self.value / dt;

        if let Some(v_old) = state.capacitor_voltage_by_node(self.node_p) {
            let v_cap = v_old;
            let i_eq = g_eq * v_cap;

            if self.node_p > 0 && self.node_p <= n {
                let idx_p = self.node_p - 1;
                eq.add_matrix(idx_p, idx_p, g_eq);
            }
            if self.node_n > 0 && self.node_n <= n {
                let idx_n = self.node_n - 1;
                eq.add_matrix(idx_n, idx_n, g_eq);
            }
            if self.node_p > 0 && self.node_n > 0 && self.node_p <= n && self.node_n <= n {
                let idx_p = self.node_p - 1;
                let idx_n = self.node_n - 1;
                eq.add_matrix(idx_p, idx_n, -(g_eq));
                eq.add_matrix(idx_n, idx_p, -(g_eq));
            }

            if self.node_p > 0 && self.node_p <= n {
                let idx_p = self.node_p - 1;
                eq.add_rhs(idx_p, i_eq);
            }
            if self.node_n > 0 && self.node_n <= n {
                let idx_n = self.node_n - 1;
                eq.add_rhs(idx_n, -(i_eq));
            }
        }
    }

    fn stamp_transient_for_element(
        &self,
        eq: &mut crate::stamping::EquationSystem,
        dt: f64,
        state: &ElementState,
        element_id: usize,
    ) {
        let n = eq.num_nodes;
        let Some(v_cap) = state.scalar_slot(ElementStateKey::new(
            element_id,
            ElementStateSlot::CapacitorVoltage,
        )) else {
            return;
        };
        let model = state
            .integration
            .capacitor(element_id, self.value, dt, v_cap);
        let g_eq = model.slope;
        let i_eq = model.history();

        if self.node_p > 0 && self.node_p <= n {
            let idx_p = self.node_p - 1;
            eq.add_matrix(idx_p, idx_p, g_eq);
            eq.add_rhs(idx_p, i_eq);
        }
        if self.node_n > 0 && self.node_n <= n {
            let idx_n = self.node_n - 1;
            eq.add_matrix(idx_n, idx_n, g_eq);
            eq.add_rhs(idx_n, -i_eq);
        }
        if self.node_p > 0 && self.node_n > 0 && self.node_p <= n && self.node_n <= n {
            let idx_p = self.node_p - 1;
            let idx_n = self.node_n - 1;
            eq.add_matrix(idx_p, idx_n, -g_eq);
            eq.add_matrix(idx_n, idx_p, -g_eq);
        }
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
}

impl Inductor {
    pub fn new(name: impl Into<String>, node_p: usize, node_n: usize, value: f64) -> Self {
        Self {
            name: name.into(),
            node_p,
            node_n,
            value: value.abs(),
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
