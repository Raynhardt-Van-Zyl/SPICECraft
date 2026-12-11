use crate::expression::EvalContext;
use std::collections::HashMap;

pub struct JitEvalContext {
    pub time: f64,
    pub variables: Vec<f64>,
    pub params: Vec<f64>,
}

impl JitEvalContext {
    pub fn new() -> Self {
        Self {
            time: 0.0,
            variables: Vec::new(),
            params: Vec::new(),
        }
    }

    pub fn with_time(mut self, time: f64) -> Self {
        self.time = time;
        self
    }

    pub fn with_variables(mut self, vars: Vec<f64>) -> Self {
        self.variables = vars;
        self
    }

    pub fn with_params(mut self, params: Vec<f64>) -> Self {
        self.params = params;
        self
    }

    pub fn from_eval_context(
        ctx: &EvalContext,
        var_map: &HashMap<String, usize>,
        param_map: &HashMap<String, usize>,
    ) -> Self {
        let mut variables = vec![0.0; var_map.len()];
        for (name, &idx) in var_map {
            if let Some(&v) = ctx.node_voltages.get(name) {
                variables[idx] = v;
            } else if let Some(&v) = ctx.branch_currents.get(name) {
                variables[idx] = v;
            }
        }

        let mut params = vec![0.0; param_map.len()];
        for (name, &idx) in param_map {
            if let Some(&v) = ctx.params.get(name) {
                params[idx] = v;
            }
        }

        Self {
            time: ctx.time,
            variables,
            params,
        }
    }
}

impl Default for JitEvalContext {
    fn default() -> Self {
        Self::new()
    }
}
