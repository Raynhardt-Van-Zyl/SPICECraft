use super::super::*;
use num_complex::Complex64;
use std::any::Any;

#[derive(Debug, Clone)]
pub struct CCVS {
    pub name: String,
    pub node_p: usize,
    pub node_n: usize,
    pub sense_source_name: Option<String>,
    pub sense_node_p: usize,
    pub sense_node_n: usize,
    pub sense_voltage: f64,
    pub sense_waveform: Option<SourceWaveform>,
    pub sense_resistance: f64,
    pub transresistance: f64,
}

impl CCVS {
    pub fn new(
        name: impl Into<String>,
        node_p: usize,
        node_n: usize,
        sense_node: usize,
        transresistance: f64,
    ) -> Self {
        Self {
            name: name.into(),
            node_p,
            node_n,
            sense_source_name: None,
            sense_node_p: sense_node,
            sense_node_n: 0,
            sense_voltage: 0.0,
            sense_waveform: None,
            sense_resistance: 1e-6,
            transresistance,
        }
    }

    pub fn with_sense_source(
        mut self,
        node_p: usize,
        node_n: usize,
        voltage: f64,
        waveform: Option<SourceWaveform>,
        resistance: f64,
    ) -> Self {
        self.sense_node_p = node_p;
        self.sense_node_n = node_n;
        self.sense_voltage = voltage;
        self.sense_waveform = waveform;
        self.sense_resistance = resistance.max(1e-12);
        self
    }

    pub fn with_sense_source_name(mut self, name: impl Into<String>) -> Self {
        self.sense_source_name = Some(name.into());
        self
    }

    fn sense_voltage_at(&self, time: Option<f64>) -> f64 {
        self.sense_waveform
            .as_ref()
            .and_then(|waveform| time.map(|time| waveform.value_at(time)))
            .unwrap_or(self.sense_voltage)
    }

    fn stamp_real(&self, eq: &mut crate::stamping::EquationSystem, time: Option<f64>) {
        let n = eq.num_nodes;

        if let Some(control_idx) = self
            .sense_source_name
            .as_ref()
            .and_then(|name| eq.branch_current_index(name))
        {
            let output_idx = eq.register_branch_current(&self.name);
            if self.node_p > 0 && self.node_p <= eq.node_unknowns {
                let idx_p = self.node_p - 1;
                eq.add_matrix(idx_p, output_idx, 1.0);
                eq.add_matrix(output_idx, idx_p, 1.0);
            }
            if self.node_n > 0 && self.node_n <= eq.node_unknowns {
                let idx_n = self.node_n - 1;
                eq.add_matrix(idx_n, output_idx, -1.0);
                eq.add_matrix(output_idx, idx_n, -1.0);
            }
            // Icontrol is positive into the controlling source's positive pin.
            // V(p) - V(n) - Rm * Icontrol = 0.
            eq.add_matrix(output_idx, control_idx, -self.transresistance);
            return;
        }

        let r_s = 1e-6;
        let g_s = 1.0 / r_s;

        if self.node_p > 0 && self.node_p <= n {
            let idx_p = self.node_p - 1;
            eq.add_matrix(idx_p, idx_p, g_s);
        }
        if self.node_n > 0 && self.node_n <= n {
            let idx_n = self.node_n - 1;
            eq.add_matrix(idx_n, idx_n, g_s);
        }
        if self.node_p > 0 && self.node_n > 0 && self.node_p <= n && self.node_n <= n {
            let idx_p = self.node_p - 1;
            let idx_n = self.node_n - 1;
            eq.add_matrix(idx_p, idx_n, -g_s);
            eq.add_matrix(idx_n, idx_p, -g_s);
        }

        // With no named branch, Icontrol = (V(sense+,sense-) - Vs) / Rs.
        // The output equation subtracts Rm * Icontrol.
        let k = -g_s * self.transresistance / self.sense_resistance;
        let source_term = k * self.sense_voltage_at(time);

        if self.node_p > 0 && self.node_p <= n {
            let idx_p = self.node_p - 1;
            eq.add_rhs(idx_p, source_term);
            if self.sense_node_p > 0 && self.sense_node_p <= n {
                eq.add_matrix(idx_p, self.sense_node_p - 1, k);
            }
            if self.sense_node_n > 0 && self.sense_node_n <= n {
                eq.add_matrix(idx_p, self.sense_node_n - 1, -k);
            }
        }
        if self.node_n > 0 && self.node_n <= n {
            let idx_n = self.node_n - 1;
            eq.add_rhs(idx_n, -source_term);
            if self.sense_node_p > 0 && self.sense_node_p <= n {
                eq.add_matrix(idx_n, self.sense_node_p - 1, -k);
            }
            if self.sense_node_n > 0 && self.sense_node_n <= n {
                eq.add_matrix(idx_n, self.sense_node_n - 1, k);
            }
        }
    }
}

impl Element for CCVS {
    fn element_type(&self) -> ElementType {
        ElementType::CCVS
    }

    fn get_nodes(&self) -> Vec<usize> {
        vec![
            self.node_p,
            self.node_n,
            self.sense_node_p,
            self.sense_node_n,
        ]
    }

    fn get_name(&self) -> &str {
        &self.name
    }

    fn stamp_dc(&self, eq: &mut crate::stamping::EquationSystem) {
        self.stamp_real(eq, None);
    }

    fn stamp_ac(&self, eq: &mut crate::stamping::ComplexEquationSystem, _omega: f64) {
        let n = eq.num_nodes;

        if let Some(control_idx) = self
            .sense_source_name
            .as_ref()
            .and_then(|name| eq.branch_current_index(name))
        {
            let output_idx = eq.register_branch_current(&self.name);
            if self.node_p > 0 && self.node_p <= eq.node_unknowns {
                let idx_p = self.node_p - 1;
                eq.add_matrix(idx_p, output_idx, Complex64::new(1.0, 0.0));
                eq.add_matrix(output_idx, idx_p, Complex64::new(1.0, 0.0));
            }
            if self.node_n > 0 && self.node_n <= eq.node_unknowns {
                let idx_n = self.node_n - 1;
                eq.add_matrix(idx_n, output_idx, Complex64::new(-1.0, 0.0));
                eq.add_matrix(output_idx, idx_n, Complex64::new(-1.0, 0.0));
            }
            eq.add_matrix(
                output_idx,
                control_idx,
                Complex64::new(-self.transresistance, 0.0),
            );
            return;
        }

        let r_s = 1e-6;
        let g_s = Complex64::new(1.0 / r_s, 0.0);
        let rm = Complex64::new(self.transresistance, 0.0);

        if self.node_p > 0 && self.node_p <= n {
            let idx_p = self.node_p - 1;
            eq.add_matrix(idx_p, idx_p, g_s);
        }
        if self.node_n > 0 && self.node_n <= n {
            let idx_n = self.node_n - 1;
            eq.add_matrix(idx_n, idx_n, g_s);
        }
        if self.node_p > 0 && self.node_n > 0 && self.node_p <= n && self.node_n <= n {
            let idx_p = self.node_p - 1;
            let idx_n = self.node_n - 1;
            eq.add_matrix(idx_p, idx_n, -(g_s));
            eq.add_matrix(idx_n, idx_p, -(g_s));
        }

        // The sense source's DC setpoint has no small-signal excitation.
        let k = -g_s * rm / self.sense_resistance;
        if self.node_p > 0 && self.node_p <= n {
            let idx_p = self.node_p - 1;
            if self.sense_node_p > 0 && self.sense_node_p <= n {
                eq.add_matrix(idx_p, self.sense_node_p - 1, k);
            }
            if self.sense_node_n > 0 && self.sense_node_n <= n {
                eq.add_matrix(idx_p, self.sense_node_n - 1, -k);
            }
        }
        if self.node_n > 0 && self.node_n <= n {
            let idx_n = self.node_n - 1;
            if self.sense_node_p > 0 && self.sense_node_p <= n {
                eq.add_matrix(idx_n, self.sense_node_p - 1, -k);
            }
            if self.sense_node_n > 0 && self.sense_node_n <= n {
                eq.add_matrix(idx_n, self.sense_node_n - 1, k);
            }
        }
    }

    fn stamp_transient(
        &self,
        eq: &mut crate::stamping::EquationSystem,
        dt: f64,
        state: &ElementState,
    ) {
        self.stamp_real(eq, Some(state.time));
        let _ = dt;
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[derive(Debug, Clone)]
pub struct CCCS {
    pub name: String,
    pub node_p: usize,
    pub node_n: usize,
    pub sense_source_name: Option<String>,
    pub sense_node_p: usize,
    pub sense_node_n: usize,
    pub sense_voltage: f64,
    pub sense_waveform: Option<SourceWaveform>,
    pub sense_resistance: f64,
    pub current_gain: f64,
}

impl CCCS {
    pub fn new(
        name: impl Into<String>,
        node_p: usize,
        node_n: usize,
        sense_node: usize,
        current_gain: f64,
    ) -> Self {
        Self {
            name: name.into(),
            node_p,
            node_n,
            sense_source_name: None,
            sense_node_p: sense_node,
            sense_node_n: 0,
            sense_voltage: 0.0,
            sense_waveform: None,
            sense_resistance: 1e-6,
            current_gain,
        }
    }

    pub fn with_sense_source(
        mut self,
        node_p: usize,
        node_n: usize,
        voltage: f64,
        waveform: Option<SourceWaveform>,
        resistance: f64,
    ) -> Self {
        self.sense_node_p = node_p;
        self.sense_node_n = node_n;
        self.sense_voltage = voltage;
        self.sense_waveform = waveform;
        self.sense_resistance = resistance.max(1e-12);
        self
    }

    pub fn with_sense_source_name(mut self, name: impl Into<String>) -> Self {
        self.sense_source_name = Some(name.into());
        self
    }

    fn sense_voltage_at(&self, time: Option<f64>) -> f64 {
        self.sense_waveform
            .as_ref()
            .and_then(|waveform| time.map(|time| waveform.value_at(time)))
            .unwrap_or(self.sense_voltage)
    }

    fn stamp_real(&self, eq: &mut crate::stamping::EquationSystem, time: Option<f64>) {
        let n = eq.num_nodes;
        if let Some(branch_idx) = self
            .sense_source_name
            .as_ref()
            .and_then(|name| eq.branch_current_index(name))
        {
            if self.node_p > 0 && self.node_p <= n {
                // A positive control current drives gain * Icontrol from p to n.
                eq.add_matrix(self.node_p - 1, branch_idx, self.current_gain);
            }
            if self.node_n > 0 && self.node_n <= n {
                eq.add_matrix(self.node_n - 1, branch_idx, -self.current_gain);
            }
            return;
        }

        // With no named branch, Icontrol = (V(sense+,sense-) - Vs) / Rs.
        let k = self.current_gain / self.sense_resistance;
        let source_term = k * self.sense_voltage_at(time);

        if self.node_p > 0 && self.node_p <= n {
            let idx_p = self.node_p - 1;
            eq.add_rhs(idx_p, source_term);
            if self.sense_node_p > 0 && self.sense_node_p <= n {
                eq.add_matrix(idx_p, self.sense_node_p - 1, k);
            }
            if self.sense_node_n > 0 && self.sense_node_n <= n {
                eq.add_matrix(idx_p, self.sense_node_n - 1, -k);
            }
        }
        if self.node_n > 0 && self.node_n <= n {
            let idx_n = self.node_n - 1;
            eq.add_rhs(idx_n, -source_term);
            if self.sense_node_p > 0 && self.sense_node_p <= n {
                eq.add_matrix(idx_n, self.sense_node_p - 1, -k);
            }
            if self.sense_node_n > 0 && self.sense_node_n <= n {
                eq.add_matrix(idx_n, self.sense_node_n - 1, k);
            }
        }
    }
}

impl Element for CCCS {
    fn element_type(&self) -> ElementType {
        ElementType::CCCS
    }

    fn get_nodes(&self) -> Vec<usize> {
        vec![
            self.node_p,
            self.node_n,
            self.sense_node_p,
            self.sense_node_n,
        ]
    }

    fn get_name(&self) -> &str {
        &self.name
    }

    fn stamp_dc(&self, eq: &mut crate::stamping::EquationSystem) {
        self.stamp_real(eq, None);
    }

    fn stamp_ac(&self, eq: &mut crate::stamping::ComplexEquationSystem, _omega: f64) {
        let n = eq.num_nodes;
        let beta = Complex64::new(self.current_gain, 0.0);

        if let Some(branch_idx) = self
            .sense_source_name
            .as_ref()
            .and_then(|name| eq.branch_current_index(name))
        {
            if self.node_p > 0 && self.node_p <= n {
                eq.add_matrix(self.node_p - 1, branch_idx, beta);
            }
            if self.node_n > 0 && self.node_n <= n {
                eq.add_matrix(self.node_n - 1, branch_idx, -beta);
            }
            return;
        }

        // The sense source's DC setpoint has no small-signal excitation.
        let k = beta / self.sense_resistance;

        if self.node_p > 0 && self.node_p <= n {
            let idx_p = self.node_p - 1;
            if self.sense_node_p > 0 && self.sense_node_p <= n {
                eq.add_matrix(idx_p, self.sense_node_p - 1, k);
            }
            if self.sense_node_n > 0 && self.sense_node_n <= n {
                eq.add_matrix(idx_p, self.sense_node_n - 1, -k);
            }
        }
        if self.node_n > 0 && self.node_n <= n {
            let idx_n = self.node_n - 1;
            if self.sense_node_p > 0 && self.sense_node_p <= n {
                eq.add_matrix(idx_n, self.sense_node_p - 1, -k);
            }
            if self.sense_node_n > 0 && self.sense_node_n <= n {
                eq.add_matrix(idx_n, self.sense_node_n - 1, k);
            }
        }
    }

    fn stamp_transient(
        &self,
        eq: &mut crate::stamping::EquationSystem,
        dt: f64,
        state: &ElementState,
    ) {
        self.stamp_real(eq, Some(state.time));
        let _ = dt;
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}
