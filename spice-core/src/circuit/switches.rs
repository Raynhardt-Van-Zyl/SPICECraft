mod hysteresis;

pub use hysteresis::HystereticSwitch;
pub(crate) use hysteresis::Latches;

use crate::circuit::elements::{Element, ElementState, ElementType};
use crate::stamping::{ComplexEquationSystem, EquationSystem};
use num_complex::Complex64;
use std::any::Any;

pub struct VoltageControlledSwitch {
    pub name: String,
    pub node_p: usize,
    pub node_n: usize,
    pub control_p: usize,
    pub control_n: usize,
    pub on_resistance: f64,
    pub off_resistance: f64,
    pub threshold: f64,
    pub state: SwitchState,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SwitchState {
    Open,
    Closed,
}

pub struct CurrentControlledSwitch {
    pub name: String,
    pub node_p: usize,
    pub node_n: usize,
    pub voltage_source_name: String,
    pub sense_node_p: usize,
    pub sense_node_n: usize,
    pub sense_voltage: f64,
    pub sense_waveform: Option<crate::circuit::elements::SourceWaveform>,
    pub sense_resistance: f64,
    pub on_resistance: f64,
    pub off_resistance: f64,
    pub threshold: f64,
    pub state: SwitchState,
}

impl VoltageControlledSwitch {
    #[allow(
        clippy::too_many_arguments,
        reason = "Keep the public switch terminal and model arguments."
    )]
    pub fn new(
        name: impl Into<String>,
        node_p: usize,
        node_n: usize,
        control_p: usize,
        control_n: usize,
        on_resistance: f64,
        off_resistance: f64,
        threshold: f64,
    ) -> Self {
        Self {
            name: name.into(),
            node_p,
            node_n,
            control_p,
            control_n,
            on_resistance,
            off_resistance,
            threshold,
            state: SwitchState::Open,
        }
    }

    pub fn update_state(&mut self, control_voltage: f64) {
        self.state = if control_voltage > self.threshold {
            SwitchState::Closed
        } else {
            SwitchState::Open
        };
    }

    pub fn get_resistance(&self) -> f64 {
        match self.state {
            SwitchState::Closed => self.on_resistance,
            SwitchState::Open => self.off_resistance,
        }
    }

    pub(crate) fn resistance_for_control(&self, control_voltage: f64) -> f64 {
        if control_voltage > self.threshold {
            self.on_resistance
        } else {
            self.off_resistance
        }
        .max(1e-12)
    }

    pub(crate) fn control_voltage(&self, state: &ElementState) -> f64 {
        let control_p = state
            .node_voltages
            .get(&self.control_p)
            .copied()
            .unwrap_or(0.0);
        let control_n = state
            .node_voltages
            .get(&self.control_n)
            .copied()
            .unwrap_or(0.0);
        control_p - control_n
    }

    fn stamp_real_conductance(
        eq: &mut EquationSystem,
        node_p: usize,
        node_n: usize,
        resistance: f64,
    ) {
        let n = eq.num_nodes;
        let g = 1.0 / resistance.max(1e-12);

        if node_p > 0 && node_p <= n {
            let idx_p = node_p - 1;
            eq.add_matrix(idx_p, idx_p, g);
        }
        if node_n > 0 && node_n <= n {
            let idx_n = node_n - 1;
            eq.add_matrix(idx_n, idx_n, g);
        }
        if node_p > 0 && node_n > 0 && node_p <= n && node_n <= n {
            let idx_p = node_p - 1;
            let idx_n = node_n - 1;
            eq.add_matrix(idx_p, idx_n, -g);
            eq.add_matrix(idx_n, idx_p, -g);
        }
    }

    fn stamp_complex_conductance(
        eq: &mut ComplexEquationSystem,
        node_p: usize,
        node_n: usize,
        resistance: f64,
    ) {
        let n = eq.num_nodes;
        let g = Complex64::new(1.0 / resistance.max(1e-12), 0.0);

        if node_p > 0 && node_p <= n {
            let idx_p = node_p - 1;
            eq.add_matrix(idx_p, idx_p, g);
        }
        if node_n > 0 && node_n <= n {
            let idx_n = node_n - 1;
            eq.add_matrix(idx_n, idx_n, g);
        }
        if node_p > 0 && node_n > 0 && node_p <= n && node_n <= n {
            let idx_p = node_p - 1;
            let idx_n = node_n - 1;
            eq.add_matrix(idx_p, idx_n, -g);
            eq.add_matrix(idx_n, idx_p, -g);
        }
    }

    pub fn stamp_dc(
        &self,
        conductance: &mut nalgebra::DMatrix<f64>,
        _rhs: &mut nalgebra::DVector<f64>,
        num_nodes: usize,
    ) {
        let g = 1.0 / self.get_resistance();

        if self.node_p < num_nodes && self.node_n < num_nodes {
            let idx_p = if self.node_p == 0 { 0 } else { self.node_p - 1 };
            let idx_n = if self.node_n == 0 { 0 } else { self.node_n - 1 };

            conductance[(idx_p, idx_p)] += g;
            conductance[(idx_n, idx_n)] += g;
            conductance[(idx_p, idx_n)] -= g;
            conductance[(idx_n, idx_p)] -= g;
        }
    }

    pub fn stamp_ac(
        &self,
        conductance: &mut nalgebra::DMatrix<Complex64>,
        _rhs: &mut nalgebra::DVector<Complex64>,
        num_nodes: usize,
        _omega: f64,
    ) {
        let g = Complex64::new(1.0 / self.get_resistance(), 0.0);

        if self.node_p < num_nodes && self.node_n < num_nodes {
            let idx_p = if self.node_p == 0 { 0 } else { self.node_p - 1 };
            let idx_n = if self.node_n == 0 { 0 } else { self.node_n - 1 };

            conductance[(idx_p, idx_p)] += g;
            conductance[(idx_n, idx_n)] += g;
            conductance[(idx_p, idx_n)] -= g;
            conductance[(idx_n, idx_p)] -= g;
        }
    }

    pub fn stamp_transient(
        &self,
        conductance: &mut nalgebra::DMatrix<f64>,
        _rhs: &mut nalgebra::DVector<f64>,
        num_nodes: usize,
        _dt: f64,
    ) {
        self.stamp_dc(conductance, _rhs, num_nodes);
    }
}

impl Element for VoltageControlledSwitch {
    fn element_type(&self) -> ElementType {
        ElementType::VoltageControlledSwitch
    }

    fn get_nodes(&self) -> Vec<usize> {
        vec![self.node_p, self.node_n, self.control_p, self.control_n]
    }

    fn get_name(&self) -> &str {
        &self.name
    }

    fn stamp_dc(&self, eq: &mut EquationSystem) {
        Self::stamp_real_conductance(eq, self.node_p, self.node_n, self.off_resistance);
    }

    fn stamp_ac(&self, eq: &mut ComplexEquationSystem, _omega: f64) {
        Self::stamp_complex_conductance(eq, self.node_p, self.node_n, self.off_resistance);
    }

    fn stamp_operating_point(&self, eq: &mut EquationSystem, state: &ElementState, _: usize) {
        Self::stamp_real_conductance(
            eq,
            self.node_p,
            self.node_n,
            self.resistance_for_control(self.control_voltage(state)),
        );
    }

    fn stamp_ac_operating_point(
        &self,
        eq: &mut ComplexEquationSystem,
        _: f64,
        state: &ElementState,
        _: usize,
    ) {
        Self::stamp_complex_conductance(
            eq,
            self.node_p,
            self.node_n,
            self.resistance_for_control(self.control_voltage(state)),
        );
    }

    fn stamp_transient(&self, eq: &mut EquationSystem, _dt: f64, state: &ElementState) {
        let control_voltage = self.control_voltage(state);
        let resistance = self.resistance_for_control(control_voltage);
        Self::stamp_real_conductance(eq, self.node_p, self.node_n, resistance);
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl CurrentControlledSwitch {
    pub fn new(
        name: impl Into<String>,
        node_p: usize,
        node_n: usize,
        voltage_source_name: impl Into<String>,
        on_resistance: f64,
        off_resistance: f64,
        threshold: f64,
    ) -> Self {
        Self {
            name: name.into(),
            node_p,
            node_n,
            voltage_source_name: voltage_source_name.into(),
            sense_node_p: 0,
            sense_node_n: 0,
            sense_voltage: 0.0,
            sense_waveform: None,
            sense_resistance: 1e-6,
            on_resistance,
            off_resistance,
            threshold,
            state: SwitchState::Open,
        }
    }

    pub fn update_state(&mut self, control_current: f64) {
        self.state = if control_current > self.threshold {
            SwitchState::Closed
        } else {
            SwitchState::Open
        };
    }

    pub fn get_resistance(&self) -> f64 {
        match self.state {
            SwitchState::Closed => self.on_resistance,
            SwitchState::Open => self.off_resistance,
        }
    }

    pub fn with_sense_source(
        mut self,
        node_p: usize,
        node_n: usize,
        voltage: f64,
        waveform: Option<crate::circuit::elements::SourceWaveform>,
        resistance: f64,
    ) -> Self {
        self.sense_node_p = node_p;
        self.sense_node_n = node_n;
        self.sense_voltage = voltage;
        self.sense_waveform = waveform;
        self.sense_resistance = resistance.max(1e-12);
        self
    }

    fn sense_voltage_at(&self, time: Option<f64>) -> f64 {
        self.sense_waveform
            .as_ref()
            .and_then(|waveform| time.map(|time| waveform.value_at(time)))
            .unwrap_or(self.sense_voltage)
    }

    // Positive current enters the sense source at its positive terminal,
    // the same direction as I(V) and the F and H controls.
    fn sense_current(&self, state: Option<&ElementState>) -> f64 {
        if let Some(current) = state.and_then(|state| {
            state
                .branch_currents
                .get(&self.voltage_source_name.to_ascii_lowercase())
                .copied()
        }) {
            return current;
        }

        let time = state.map(|state| state.time);
        let source_voltage = self.sense_voltage_at(time);
        let terminal_voltage = state
            .map(|state| {
                let vp = state
                    .node_voltages
                    .get(&self.sense_node_p)
                    .copied()
                    .unwrap_or(0.0);
                let vn = state
                    .node_voltages
                    .get(&self.sense_node_n)
                    .copied()
                    .unwrap_or(0.0);
                vp - vn
            })
            .unwrap_or(0.0);
        (terminal_voltage - source_voltage) / self.sense_resistance
    }

    pub(crate) fn resistance_for_state(&self, state: Option<&ElementState>) -> f64 {
        if self.sense_current(state) > self.threshold {
            self.on_resistance
        } else {
            self.off_resistance
        }
        .max(1e-12)
    }

    pub fn stamp_dc(
        &self,
        conductance: &mut nalgebra::DMatrix<f64>,
        _rhs: &mut nalgebra::DVector<f64>,
        num_nodes: usize,
    ) {
        let g = 1.0 / self.get_resistance();

        if self.node_p < num_nodes && self.node_n < num_nodes {
            let idx_p = if self.node_p == 0 { 0 } else { self.node_p - 1 };
            let idx_n = if self.node_n == 0 { 0 } else { self.node_n - 1 };

            conductance[(idx_p, idx_p)] += g;
            conductance[(idx_n, idx_n)] += g;
            conductance[(idx_p, idx_n)] -= g;
            conductance[(idx_n, idx_p)] -= g;
        }
    }
}

impl Element for CurrentControlledSwitch {
    fn element_type(&self) -> ElementType {
        ElementType::CurrentControlledSwitch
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

    fn stamp_dc(&self, eq: &mut EquationSystem) {
        VoltageControlledSwitch::stamp_real_conductance(
            eq,
            self.node_p,
            self.node_n,
            self.resistance_for_state(None),
        );
    }

    fn stamp_ac(&self, eq: &mut ComplexEquationSystem, _omega: f64) {
        VoltageControlledSwitch::stamp_complex_conductance(
            eq,
            self.node_p,
            self.node_n,
            self.resistance_for_state(None),
        );
    }

    fn stamp_operating_point(&self, eq: &mut EquationSystem, state: &ElementState, _: usize) {
        VoltageControlledSwitch::stamp_real_conductance(
            eq,
            self.node_p,
            self.node_n,
            self.resistance_for_state(Some(state)),
        );
    }

    fn stamp_ac_operating_point(
        &self,
        eq: &mut ComplexEquationSystem,
        _: f64,
        state: &ElementState,
        _: usize,
    ) {
        VoltageControlledSwitch::stamp_complex_conductance(
            eq,
            self.node_p,
            self.node_n,
            self.resistance_for_state(Some(state)),
        );
    }

    fn stamp_transient(&self, eq: &mut EquationSystem, _dt: f64, state: &ElementState) {
        VoltageControlledSwitch::stamp_real_conductance(
            eq,
            self.node_p,
            self.node_n,
            self.resistance_for_state(Some(state)),
        );
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

pub fn parse_switch(line: &str) -> Option<SwitchParseResult> {
    let parts: Vec<&str> = line.split_whitespace().collect();

    if parts.is_empty() {
        return None;
    }

    let name = parts[0];

    if name.starts_with('S') && !name.starts_with("SUBCKT") && parts.len() >= 6 {
        let node_p = parts[1];
        let node_n = parts[2];
        let control_p = parts[3];
        let control_n = parts[4];
        let on_res = parts.get(5).and_then(|s| s.parse().ok()).unwrap_or(1e3);
        let off_res = parts.get(6).and_then(|s| s.parse().ok()).unwrap_or(1e9);
        let threshold = parts.get(7).and_then(|s| s.parse().ok()).unwrap_or(0.5);

        return Some(SwitchParseResult::VoltageControlled(
            VoltageControlledSwitch {
                name: name.to_string(),
                node_p: 0,
                node_n: 0,
                control_p: 0,
                control_n: 0,
                on_resistance: on_res,
                off_resistance: off_res,
                threshold,
                state: SwitchState::Open,
            },
            (
                node_p.to_string(),
                node_n.to_string(),
                control_p.to_string(),
                control_n.to_string(),
            ),
        ));
    }

    if name.starts_with('W') && parts.len() >= 5 {
        let node_p = parts[1];
        let node_n = parts[2];
        let vs_name = parts[3];
        let on_res = parts.get(4).and_then(|s| s.parse().ok()).unwrap_or(1e3);
        let off_res = parts.get(5).and_then(|s| s.parse().ok()).unwrap_or(1e9);
        let threshold = parts.get(6).and_then(|s| s.parse().ok()).unwrap_or(0.0);

        return Some(SwitchParseResult::CurrentControlled(
            CurrentControlledSwitch {
                name: name.to_string(),
                node_p: 0,
                node_n: 0,
                voltage_source_name: vs_name.to_string(),
                sense_node_p: 0,
                sense_node_n: 0,
                sense_voltage: 0.0,
                sense_waveform: None,
                sense_resistance: 1e-6,
                on_resistance: on_res,
                off_resistance: off_res,
                threshold,
                state: SwitchState::Open,
            },
            (node_p.to_string(), node_n.to_string()),
        ));
    }

    None
}

pub enum SwitchParseResult {
    VoltageControlled(VoltageControlledSwitch, (String, String, String, String)),
    CurrentControlled(CurrentControlledSwitch, (String, String)),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_voltage_switch_creation() {
        let sw = VoltageControlledSwitch::new("S1", 1, 2, 3, 4, 1e3, 1e9, 0.5);
        assert_eq!(sw.name, "S1");
        assert_eq!(sw.state, SwitchState::Open);
    }

    #[test]
    fn test_voltage_switch_update() {
        let mut sw = VoltageControlledSwitch::new("S1", 1, 2, 3, 4, 1e3, 1e9, 0.5);
        sw.update_state(1.0);
        assert_eq!(sw.state, SwitchState::Closed);
        sw.update_state(0.0);
        assert_eq!(sw.state, SwitchState::Open);
    }

    #[test]
    fn test_switch_resistance() {
        let mut sw = VoltageControlledSwitch::new("S1", 1, 2, 3, 4, 100.0, 1e9, 0.5);
        assert!((sw.get_resistance() - 1e9).abs() < 1e6);
        sw.update_state(1.0);
        assert!((sw.get_resistance() - 100.0).abs() < 0.1);
    }

    #[test]
    fn current_switch_prefers_branch_current_state() {
        let sw = CurrentControlledSwitch::new("W1", 1, 2, "VSENSE", 10.0, 1e9, 0.5e-3);
        let mut state = ElementState::new();
        state.branch_currents.insert("vsense".to_string(), 1e-3);

        assert!((sw.resistance_for_state(Some(&state)) - 10.0).abs() < 1e-12);
        state.branch_currents.insert("vsense".to_string(), -1e-3);
        assert_eq!(sw.resistance_for_state(Some(&state)), 1e9);
    }

    #[test]
    fn current_switch_derives_the_same_direction_from_terminal_voltages() {
        // 1 V across a 0.5 V source behind 1 Ω pushes 0.5 A into its
        // positive terminal. Swapping the drive reverses the current.
        let sw = CurrentControlledSwitch::new("W1", 1, 2, "VSENSE", 10.0, 1e9, 0.4)
            .with_sense_source(3, 0, 0.5, None, 1.0);
        let mut state = ElementState::new();
        state.node_voltages.insert(3, 1.0);
        assert_eq!(sw.resistance_for_state(Some(&state)), 10.0);
        state.node_voltages.insert(3, 0.0);
        assert_eq!(sw.resistance_for_state(Some(&state)), 1e9);
    }
}
