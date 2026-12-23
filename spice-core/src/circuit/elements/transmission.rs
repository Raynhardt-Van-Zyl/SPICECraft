use super::*;
use num_complex::Complex64;
use std::any::Any;

fn find_delayed_index(time_buffer: &[f64], target_time: f64) -> Option<usize> {
    if target_time < 0.0 {
        return None;
    }
    time_buffer.iter().position(|&time| time >= target_time)
}

/// Incomplete: each port only loads its own nodes, so nothing reaches the far end.
/// Netlist import refuses these lines. Do not add one to a circuit.
pub struct LosslessTransmissionLine {
    pub name: String,
    pub node_p1: usize,
    pub node_n1: usize,
    pub node_p2: usize,
    pub node_n2: usize,
    pub z0: f64,
    pub td: f64,
    pub delay_buffer_size: usize,
    v1_history: Vec<f64>,
    i1_history: Vec<f64>,
    v2_history: Vec<f64>,
    i2_history: Vec<f64>,
    time_buffer: Vec<f64>,
}

impl LosslessTransmissionLine {
    pub fn new(
        name: impl Into<String>,
        node_p1: usize,
        node_n1: usize,
        node_p2: usize,
        node_n2: usize,
        z0: f64,
        td: f64,
    ) -> Self {
        let delay_buffer_size = 1000;
        Self {
            name: name.into(),
            node_p1,
            node_n1,
            node_p2,
            node_n2,
            z0,
            td,
            delay_buffer_size,
            v1_history: vec![0.0; delay_buffer_size],
            i1_history: vec![0.0; delay_buffer_size],
            v2_history: vec![0.0; delay_buffer_size],
            i2_history: vec![0.0; delay_buffer_size],
            time_buffer: vec![0.0; delay_buffer_size],
        }
    }

    #[allow(dead_code)]
    fn update_history(&mut self, time: f64, v1: f64, i1: f64, v2: f64, i2: f64) {
        let n = self.v1_history.len();
        for i in (1..n).rev() {
            self.v1_history[i] = self.v1_history[i - 1];
            self.i1_history[i] = self.i1_history[i - 1];
            self.v2_history[i] = self.v2_history[i - 1];
            self.i2_history[i] = self.i2_history[i - 1];
            self.time_buffer[i] = self.time_buffer[i - 1];
        }
        self.v1_history[0] = v1;
        self.i1_history[0] = i1;
        self.v2_history[0] = v2;
        self.i2_history[0] = i2;
        self.time_buffer[0] = time;
    }
}

impl Element for LosslessTransmissionLine {
    fn element_type(&self) -> ElementType {
        ElementType::LosslessTransmissionLine
    }

    fn get_nodes(&self) -> Vec<usize> {
        vec![self.node_p1, self.node_n1, self.node_p2, self.node_n2]
    }

    fn get_name(&self) -> &str {
        &self.name
    }

    fn stamp_dc(&self, eq: &mut crate::stamping::EquationSystem) {
        let n = eq.num_nodes;
        let g = 1.0 / self.z0;

        if self.node_p1 > 0 && self.node_p1 <= n {
            let idx = self.node_p1 - 1;
            eq.add_matrix(idx, idx, g);
        }
        if self.node_n1 > 0 && self.node_n1 <= n {
            let idx = self.node_n1 - 1;
            eq.add_matrix(idx, idx, g);
        }
        if self.node_p2 > 0 && self.node_p2 <= n {
            let idx = self.node_p2 - 1;
            eq.add_matrix(idx, idx, g);
        }
        if self.node_n2 > 0 && self.node_n2 <= n {
            let idx = self.node_n2 - 1;
            eq.add_matrix(idx, idx, g);
        }
    }

    fn stamp_ac(&self, eq: &mut crate::stamping::ComplexEquationSystem, omega: f64) {
        let n = eq.num_nodes;
        let z0 = Complex64::new(self.z0, 0.0);
        let _gamma = Complex64::new(0.0, omega / 3e8_f64.max(1.0));
        let zc = z0;
        let g = 1.0 / zc;

        if self.node_p1 > 0 && self.node_p1 <= n {
            let idx = self.node_p1 - 1;
            eq.add_matrix(idx, idx, g);
        }
        if self.node_n1 > 0 && self.node_n1 <= n {
            let idx = self.node_n1 - 1;
            eq.add_matrix(idx, idx, g);
        }
        if self.node_p2 > 0 && self.node_p2 <= n {
            let idx = self.node_p2 - 1;
            eq.add_matrix(idx, idx, g);
        }
        if self.node_n2 > 0 && self.node_n2 <= n {
            let idx = self.node_n2 - 1;
            eq.add_matrix(idx, idx, g);
        }
    }

    fn stamp_transient(
        &self,
        eq: &mut crate::stamping::EquationSystem,
        dt: f64,
        state: &ElementState,
    ) {
        let n = eq.num_nodes;
        let time = state.time;
        let g = 1.0 / self.z0;

        let v1 = state.capacitor_voltage_by_node(self.node_p1).unwrap_or(0.0);
        let v2 = state.capacitor_voltage_by_node(self.node_p2).unwrap_or(0.0);

        let delayed = find_delayed_index(&self.time_buffer, time - self.td);

        let (v1_delayed, i1_delayed, v2_delayed, i2_delayed) = if let Some(idx) = delayed {
            (
                self.v1_history[idx],
                self.i1_history[idx],
                self.v2_history[idx],
                self.i2_history[idx],
            )
        } else {
            (0.0, 0.0, 0.0, 0.0)
        };

        let i1_eq = if self.td > 0.0 {
            i1_delayed + v2_delayed / self.z0
        } else {
            v1 / self.z0
        };

        let i2_eq = if self.td > 0.0 {
            i2_delayed + v1_delayed / self.z0
        } else {
            v2 / self.z0
        };

        if self.node_p1 > 0 && self.node_p1 <= n {
            let idx = self.node_p1 - 1;
            eq.add_matrix(idx, idx, g);
            eq.add_rhs(idx, i1_eq);
        }
        if self.node_n1 > 0 && self.node_n1 <= n {
            let idx = self.node_n1 - 1;
            eq.add_matrix(idx, idx, g);
            eq.add_rhs(idx, -i1_eq);
        }
        if self.node_p2 > 0 && self.node_p2 <= n {
            let idx = self.node_p2 - 1;
            eq.add_matrix(idx, idx, g);
            eq.add_rhs(idx, i2_eq);
        }
        if self.node_n2 > 0 && self.node_n2 <= n {
            let idx = self.node_n2 - 1;
            eq.add_matrix(idx, idx, g);
            eq.add_rhs(idx, -i2_eq);
        }

        let _ = dt;
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[derive(Debug, Clone)]
/// Incomplete: each port only loads its own nodes, so nothing reaches the far end.
/// Netlist import refuses these lines. Do not add one to a circuit.
pub struct LossyTransmissionLine {
    pub name: String,
    pub node_p1: usize,
    pub node_n1: usize,
    pub node_p2: usize,
    pub node_n2: usize,
    pub r: f64,
    pub l: f64,
    pub g: f64,
    pub c: f64,
    pub length: f64,
    pub td: f64,
    pub reltol: f64,
    pub v1_history: Vec<f64>,
    pub i1_history: Vec<f64>,
    pub v2_history: Vec<f64>,
    pub i2_history: Vec<f64>,
    pub time_buffer: Vec<f64>,
}

impl LossyTransmissionLine {
    #[allow(
        clippy::too_many_arguments,
        reason = "Keep the public four-terminal RLGC constructor signature."
    )]
    pub fn new(
        name: impl Into<String>,
        node_p1: usize,
        node_n1: usize,
        node_p2: usize,
        node_n2: usize,
        r: f64,
        l: f64,
        g: f64,
        c: f64,
        length: f64,
    ) -> Self {
        let velocity = 1.0 / (l * c).sqrt();
        let td = length / velocity;
        let history_size = 1000;

        Self {
            name: name.into(),
            node_p1,
            node_n1,
            node_p2,
            node_n2,
            r,
            l,
            g,
            c,
            length,
            td,
            reltol: 1e-6,
            v1_history: vec![0.0; history_size],
            i1_history: vec![0.0; history_size],
            v2_history: vec![0.0; history_size],
            i2_history: vec![0.0; history_size],
            time_buffer: vec![0.0; history_size],
        }
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "Keep the public four-terminal RLGC constructor signature."
    )]
    pub fn with_td(
        name: impl Into<String>,
        node_p1: usize,
        node_n1: usize,
        node_p2: usize,
        node_n2: usize,
        r: f64,
        l: f64,
        g: f64,
        c: f64,
        td: f64,
    ) -> Self {
        let history_size = 1000;

        Self {
            name: name.into(),
            node_p1,
            node_n1,
            node_p2,
            node_n2,
            r,
            l,
            g,
            c,
            length: td,
            td,
            reltol: 1e-6,
            v1_history: vec![0.0; history_size],
            i1_history: vec![0.0; history_size],
            v2_history: vec![0.0; history_size],
            i2_history: vec![0.0; history_size],
            time_buffer: vec![0.0; history_size],
        }
    }

    fn compute_ltra_step(
        &self,
        v1_prev: f64,
        i1_prev: f64,
        v2_prev: f64,
        i2_prev: f64,
        dt: f64,
    ) -> (f64, f64, f64, f64) {
        let r = self.r;
        let l = self.l;
        let _g = self.g;
        let c = self.c;

        let alpha = r / (2.0 * l);
        let _beta = 1.0 / (l * c).sqrt();

        let v1_new = v1_prev * (-alpha * dt).exp();
        let v2_new = v2_prev * (-alpha * dt).exp();

        let i1_new = i1_prev * (-alpha * dt).exp() - (v1_prev / self.l) * dt;
        let i2_new = i2_prev * (-alpha * dt).exp() - (v2_prev / self.l) * dt;

        (v1_new, i1_new, v2_new, i2_new)
    }
}

impl Element for LossyTransmissionLine {
    fn element_type(&self) -> ElementType {
        ElementType::LossyTransmissionLine
    }

    fn get_nodes(&self) -> Vec<usize> {
        vec![self.node_p1, self.node_n1, self.node_p2, self.node_n2]
    }

    fn get_name(&self) -> &str {
        &self.name
    }

    fn stamp_dc(&self, eq: &mut crate::stamping::EquationSystem) {
        let n = eq.num_nodes;
        let r = self.r * self.length;
        let _g = self.g * self.length;

        let g_eq = if r > 0.0 { 1.0 / r } else { 1e-6 };

        if self.node_p1 > 0 && self.node_p1 <= n {
            let idx = self.node_p1 - 1;
            eq.add_matrix(idx, idx, g_eq);
        }
        if self.node_n1 > 0 && self.node_n1 <= n {
            let idx = self.node_n1 - 1;
            eq.add_matrix(idx, idx, g_eq);
        }
        if self.node_p2 > 0 && self.node_p2 <= n {
            let idx = self.node_p2 - 1;
            eq.add_matrix(idx, idx, g_eq);
        }
        if self.node_n2 > 0 && self.node_n2 <= n {
            let idx = self.node_n2 - 1;
            eq.add_matrix(idx, idx, g_eq);
        }
    }

    fn stamp_ac(&self, eq: &mut crate::stamping::ComplexEquationSystem, omega: f64) {
        let n = eq.num_nodes;
        let r = self.r * self.length;
        let l = self.l * self.length;
        let g = self.g * self.length;
        let c = self.c * self.length;

        let z = Complex64::new(r, omega * l);
        let y = Complex64::new(g, omega * c);

        let gamma_sq = z * y;
        let _gamma = gamma_sq.sqrt();

        let zc = (z / y).sqrt();

        let g_eq = 1.0 / zc;

        if self.node_p1 > 0 && self.node_p1 <= n {
            let idx = self.node_p1 - 1;
            eq.add_matrix(idx, idx, g_eq);
        }
        if self.node_n1 > 0 && self.node_n1 <= n {
            let idx = self.node_n1 - 1;
            eq.add_matrix(idx, idx, g_eq);
        }
        if self.node_p2 > 0 && self.node_p2 <= n {
            let idx = self.node_p2 - 1;
            eq.add_matrix(idx, idx, g_eq);
        }
        if self.node_n2 > 0 && self.node_n2 <= n {
            let idx = self.node_n2 - 1;
            eq.add_matrix(idx, idx, g_eq);
        }
    }

    fn stamp_transient(
        &self,
        eq: &mut crate::stamping::EquationSystem,
        dt: f64,
        state: &ElementState,
    ) {
        let n = eq.num_nodes;
        let time = state.time;

        let v1 = state.capacitor_voltage_by_node(self.node_p1).unwrap_or(0.0);
        let v2 = state.capacitor_voltage_by_node(self.node_p2).unwrap_or(0.0);

        let delayed = find_delayed_index(&self.time_buffer, time - self.td);

        let (v1_prev, i1_prev, v2_prev, i2_prev) = if let Some(idx) = delayed {
            (
                self.v1_history[idx],
                self.i1_history[idx],
                self.v2_history[idx],
                self.i2_history[idx],
            )
        } else {
            (v1, 0.0, v2, 0.0)
        };

        let (v1_new, _i1_new, v2_new, _i2_new) =
            self.compute_ltra_step(v1_prev, i1_prev, v2_prev, i2_prev, dt);

        let _r = self.r * self.length;
        let l = self.l * self.length;
        let l_eq = if l > 0.0 { l / dt } else { 1e-6 };

        if self.node_p1 > 0 && self.node_p1 <= n {
            let idx = self.node_p1 - 1;
            eq.add_matrix(idx, idx, l_eq);
            eq.add_rhs(idx, l_eq * v1_new);
        }
        if self.node_n1 > 0 && self.node_n1 <= n {
            let idx = self.node_n1 - 1;
            eq.add_matrix(idx, idx, l_eq);
            eq.add_rhs(idx, -l_eq * v1_new);
        }
        if self.node_p2 > 0 && self.node_p2 <= n {
            let idx = self.node_p2 - 1;
            eq.add_matrix(idx, idx, l_eq);
            eq.add_rhs(idx, l_eq * v2_new);
        }
        if self.node_n2 > 0 && self.node_n2 <= n {
            let idx = self.node_n2 - 1;
            eq.add_matrix(idx, idx, l_eq);
            eq.add_rhs(idx, -l_eq * v2_new);
        }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}
