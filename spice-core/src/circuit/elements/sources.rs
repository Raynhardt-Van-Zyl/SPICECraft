use super::*;
use num_complex::Complex64;
use std::any::Any;
use std::collections::HashMap;

#[derive(Debug, Clone)]
pub struct VoltageSource {
    pub name: String,
    pub node_p: usize,
    pub node_n: usize,
    pub value: f64,
    pub ac_magnitude: f64,
    pub ac_phase: f64,
    /// Independent DISTOF1 excitation as (peak amplitude, phase in degrees).
    pub disto_f1: Option<(f64, f64)>,
    pub waveform: Option<SourceWaveform>,
}

impl VoltageSource {
    pub fn new(name: impl Into<String>, node_p: usize, node_n: usize, value: f64) -> Self {
        Self {
            name: name.into(),
            node_p,
            node_n,
            value,
            ac_magnitude: 0.0,
            ac_phase: 0.0,
            disto_f1: None,
            waveform: None,
        }
    }

    pub fn dc(name: impl Into<String>, node_p: usize, node_n: usize, value: f64) -> Self {
        Self::new(name, node_p, node_n, value)
    }

    pub fn ac(
        name: impl Into<String>,
        node_p: usize,
        node_n: usize,
        magnitude: f64,
        phase: f64,
    ) -> Self {
        Self {
            name: name.into(),
            node_p,
            node_n,
            value: 0.0,
            ac_magnitude: magnitude,
            ac_phase: phase,
            disto_f1: None,
            waveform: None,
        }
    }

    fn series_resistance() -> f64 {
        1e-6
    }

    fn transient_value(&self, time: f64) -> f64 {
        self.waveform
            .as_ref()
            .map(|waveform| waveform.value_at(time))
            .unwrap_or(self.value)
    }

    pub(crate) fn stamp_value(&self, eq: &mut crate::stamping::EquationSystem, value: f64) {
        let n = eq.num_nodes;
        if let Some(branch_idx) = eq.branch_current_index(&self.name) {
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
            eq.add_rhs(branch_idx, value);
            return;
        }

        let r_s = Self::series_resistance();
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
            eq.add_matrix(idx_p, idx_n, -(g_s));
            eq.add_matrix(idx_n, idx_p, -(g_s));
        }

        let i_s = value / r_s;
        if self.node_p > 0 && self.node_p <= n {
            let idx_p = self.node_p - 1;
            eq.add_rhs(idx_p, i_s);
        }
        if self.node_n > 0 && self.node_n <= n {
            let idx_n = self.node_n - 1;
            eq.add_rhs(idx_n, -(i_s));
        }
    }
}

impl Element for VoltageSource {
    fn element_type(&self) -> ElementType {
        ElementType::VoltageSource
    }

    fn get_nodes(&self) -> Vec<usize> {
        vec![self.node_p, self.node_n]
    }

    fn get_name(&self) -> &str {
        &self.name
    }

    fn stamp_dc(&self, eq: &mut crate::stamping::EquationSystem) {
        self.stamp_value(eq, self.value);
    }

    fn stamp_ac(&self, eq: &mut crate::stamping::ComplexEquationSystem, _omega: f64) {
        let n = eq.num_nodes;
        let phase_rad = self.ac_phase * std::f64::consts::PI / 180.0;
        let ac_value = Complex64::new(
            self.ac_magnitude * phase_rad.cos(),
            self.ac_magnitude * phase_rad.sin(),
        );

        if let Some(branch_idx) = eq.branch_current_index(&self.name) {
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
            eq.add_rhs(branch_idx, ac_value);
            return;
        }

        let r_s = Self::series_resistance();
        let g_s = Complex64::new(1.0 / r_s, 0.0);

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

        let i_s = ac_value / r_s;

        if self.node_p > 0 && self.node_p <= n {
            let idx_p = self.node_p - 1;
            eq.add_rhs(idx_p, i_s);
        }
        if self.node_n > 0 && self.node_n <= n {
            let idx_n = self.node_n - 1;
            eq.add_rhs(idx_n, -(i_s));
        }
    }

    fn stamp_transient(
        &self,
        eq: &mut crate::stamping::EquationSystem,
        _dt: f64,
        state: &ElementState,
    ) {
        self.stamp_value(eq, self.transient_value(state.time));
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
pub struct CurrentSource {
    pub name: String,
    pub node_p: usize,
    pub node_n: usize,
    pub value: f64,
    pub ac_magnitude: f64,
    pub ac_phase: f64,
    /// Independent DISTOF1 excitation as (peak amplitude, phase in degrees).
    pub disto_f1: Option<(f64, f64)>,
    pub waveform: Option<SourceWaveform>,
}

impl CurrentSource {
    pub fn new(name: impl Into<String>, node_p: usize, node_n: usize, value: f64) -> Self {
        Self {
            name: name.into(),
            node_p,
            node_n,
            value,
            ac_magnitude: 0.0,
            ac_phase: 0.0,
            disto_f1: None,
            waveform: None,
        }
    }

    fn transient_value(&self, time: f64) -> f64 {
        self.waveform
            .as_ref()
            .map(|waveform| waveform.value_at(time))
            .unwrap_or(self.value)
    }

    pub(crate) fn stamp_value(&self, eq: &mut crate::stamping::EquationSystem, value: f64) {
        let n = eq.num_nodes;
        if self.node_p > 0 && self.node_p <= n {
            let idx_p = self.node_p - 1;
            eq.add_rhs(idx_p, -(value));
        }
        if self.node_n > 0 && self.node_n <= n {
            let idx_n = self.node_n - 1;
            eq.add_rhs(idx_n, value);
        }
    }
}

impl Element for CurrentSource {
    fn element_type(&self) -> ElementType {
        ElementType::CurrentSource
    }

    fn get_nodes(&self) -> Vec<usize> {
        vec![self.node_p, self.node_n]
    }

    fn get_name(&self) -> &str {
        &self.name
    }

    fn stamp_dc(&self, eq: &mut crate::stamping::EquationSystem) {
        self.stamp_value(eq, self.value);
    }

    fn stamp_ac(&self, eq: &mut crate::stamping::ComplexEquationSystem, _omega: f64) {
        let n = eq.num_nodes;
        let phase_rad = self.ac_phase * std::f64::consts::PI / 180.0;
        let ac_value = Complex64::new(
            self.ac_magnitude * phase_rad.cos(),
            self.ac_magnitude * phase_rad.sin(),
        );

        if self.node_p > 0 && self.node_p <= n {
            let idx_p = self.node_p - 1;
            eq.add_rhs(idx_p, -(ac_value));
        }
        if self.node_n > 0 && self.node_n <= n {
            let idx_n = self.node_n - 1;
            eq.add_rhs(idx_n, ac_value);
        }
    }

    fn stamp_transient(
        &self,
        eq: &mut crate::stamping::EquationSystem,
        _dt: f64,
        state: &ElementState,
    ) {
        self.stamp_value(eq, self.transient_value(state.time));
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
pub struct BehavioralVoltageSource {
    pub name: String,
    pub node_p: usize,
    pub node_n: usize,
    pub expression: crate::expression::Expr,
    pub params: HashMap<String, f64>,
}

impl BehavioralVoltageSource {
    pub(crate) const SERIES_RESISTANCE: f64 = 1e-6;

    fn stamp_conductance(&self, n: usize, mut add: impl FnMut(usize, usize, f64)) {
        let g = 1.0 / Self::SERIES_RESISTANCE;
        for (node, opposite) in [(self.node_p, self.node_n), (self.node_n, self.node_p)] {
            if node > 0 && node <= n {
                add(node - 1, node - 1, g);
                if opposite > 0 && opposite <= n {
                    add(node - 1, opposite - 1, -g);
                }
            }
        }
    }

    pub fn new(
        name: impl Into<String>,
        node_p: usize,
        node_n: usize,
        expression: crate::expression::Expr,
    ) -> Self {
        Self {
            name: name.into(),
            node_p,
            node_n,
            expression,
            params: HashMap::new(),
        }
    }

    pub fn with_params(mut self, params: HashMap<String, f64>) -> Self {
        self.params = params;
        self
    }
}

impl Element for BehavioralVoltageSource {
    fn element_type(&self) -> ElementType {
        ElementType::BehavioralVoltageSource
    }

    fn get_nodes(&self) -> Vec<usize> {
        vec![self.node_p, self.node_n]
    }

    fn get_name(&self) -> &str {
        &self.name
    }

    fn stamp_dc(&self, eq: &mut crate::stamping::EquationSystem) {
        let n = eq.num_nodes;
        self.stamp_conductance(n, |row, col, g| eq.add_matrix(row, col, g));

        let mut ctx = crate::expression::EvalContext::new();
        for (k, v) in &self.params {
            ctx = ctx.with_param(k, *v);
        }
        if let Some(voltage) = self.expression.evaluate(&ctx) {
            let i_s = voltage / Self::SERIES_RESISTANCE;
            if self.node_p > 0 && self.node_p <= n {
                let idx_p = self.node_p - 1;
                eq.add_rhs(idx_p, i_s);
            }
            if self.node_n > 0 && self.node_n <= n {
                let idx_n = self.node_n - 1;
                eq.add_rhs(idx_n, -(i_s));
            }
        }
    }

    fn stamp_ac(&self, eq: &mut crate::stamping::ComplexEquationSystem, _omega: f64) {
        // The constant voltage has no AC excitation. Retain the same series
        // resistance as DC. Live sources are stamped by MNA.
        self.stamp_conductance(eq.num_nodes, |row, col, g| {
            eq.add_matrix(row, col, Complex64::new(g, 0.0));
        });
    }

    fn stamp_transient(
        &self,
        eq: &mut crate::stamping::EquationSystem,
        _dt: f64,
        state: &ElementState,
    ) {
        let n = eq.num_nodes;
        self.stamp_conductance(n, |row, col, g| eq.add_matrix(row, col, g));

        let mut ctx = crate::expression::EvalContext::new();
        ctx = ctx.with_time(state.time);
        for (k, v) in &self.params {
            ctx = ctx.with_param(k, *v);
        }
        if let Some(voltage) = self.expression.evaluate(&ctx) {
            let i_s = voltage / Self::SERIES_RESISTANCE;
            if self.node_p > 0 && self.node_p <= n {
                let idx_p = self.node_p - 1;
                eq.add_rhs(idx_p, i_s);
            }
            if self.node_n > 0 && self.node_n <= n {
                let idx_n = self.node_n - 1;
                eq.add_rhs(idx_n, -(i_s));
            }
        }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[derive(Debug, Clone)]
pub struct BehavioralCurrentSource {
    pub name: String,
    pub node_p: usize,
    pub node_n: usize,
    pub expression: crate::expression::Expr,
    pub params: HashMap<String, f64>,
}

impl BehavioralCurrentSource {
    pub fn new(
        name: impl Into<String>,
        node_p: usize,
        node_n: usize,
        expression: crate::expression::Expr,
    ) -> Self {
        Self {
            name: name.into(),
            node_p,
            node_n,
            expression,
            params: HashMap::new(),
        }
    }

    pub fn with_params(mut self, params: HashMap<String, f64>) -> Self {
        self.params = params;
        self
    }
}

impl Element for BehavioralCurrentSource {
    fn element_type(&self) -> ElementType {
        ElementType::BehavioralCurrentSource
    }

    fn get_nodes(&self) -> Vec<usize> {
        vec![self.node_p, self.node_n]
    }

    fn get_name(&self) -> &str {
        &self.name
    }

    fn stamp_dc(&self, eq: &mut crate::stamping::EquationSystem) {
        let n = eq.num_nodes;

        let mut ctx = crate::expression::EvalContext::new();
        for (k, v) in &self.params {
            ctx = ctx.with_param(k, *v);
        }
        if let Some(current) = self.expression.evaluate(&ctx) {
            if self.node_p > 0 && self.node_p <= n {
                let idx_p = self.node_p - 1;
                eq.add_rhs(idx_p, -(current));
            }
            if self.node_n > 0 && self.node_n <= n {
                let idx_n = self.node_n - 1;
                eq.add_rhs(idx_n, current);
            }
        }
    }

    fn stamp_ac(&self, _eq: &mut crate::stamping::ComplexEquationSystem, _omega: f64) {
        // A constant current source is open in small-signal analysis.
    }

    fn stamp_transient(
        &self,
        eq: &mut crate::stamping::EquationSystem,
        _dt: f64,
        state: &ElementState,
    ) {
        let n = eq.num_nodes;

        let mut ctx = crate::expression::EvalContext::new();
        ctx = ctx.with_time(state.time);
        for (k, v) in &self.params {
            ctx = ctx.with_param(k, *v);
        }
        if let Some(current) = self.expression.evaluate(&ctx) {
            if self.node_p > 0 && self.node_p <= n {
                let idx_p = self.node_p - 1;
                eq.add_rhs(idx_p, -(current));
            }
            if self.node_n > 0 && self.node_n <= n {
                let idx_n = self.node_n - 1;
                eq.add_rhs(idx_n, current);
            }
        }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}
