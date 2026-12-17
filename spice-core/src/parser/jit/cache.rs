use super::{JitCompiledExpr, JitEvalContext};
use crate::expression::{EvalContext, Expr};
use std::collections::HashMap;

pub struct JitExpressionCache {
    cache: HashMap<String, JitCompiledExpr>,
    max_size: usize,
}

impl Default for JitExpressionCache {
    fn default() -> Self {
        Self::new()
    }
}

impl JitExpressionCache {
    pub fn new() -> Self {
        Self {
            cache: HashMap::new(),
            max_size: 1024,
        }
    }

    pub fn with_max_size(max_size: usize) -> Self {
        Self {
            cache: HashMap::new(),
            max_size,
        }
    }

    pub fn get_or_compile(&mut self, expr: &Expr) -> &JitCompiledExpr {
        // Debug formatting is itself recursive, so validate before computing a key.
        let key = match expr.check_limits() {
            Ok(()) => format!("{expr:?}"),
            Err(_) => String::new(),
        };
        if self.cache.contains_key(&key) {
            return self.cache.get(&key).unwrap();
        }

        if self.cache.len() >= self.max_size {
            let oldest_key = self.cache.keys().next().cloned();
            if let Some(k) = oldest_key {
                self.cache.remove(&k);
            }
        }
        self.cache
            .entry(key)
            .or_insert_with(|| JitCompiledExpr::compile(expr))
    }

    pub fn compile_and_evaluate(&mut self, expr: &Expr, ctx: &EvalContext) -> Option<f64> {
        let jit_expr = self.get_or_compile(expr);
        let var_map = &jit_expr.var_indices;
        let param_map = &jit_expr.param_indices;
        let jit_ctx = JitEvalContext::from_eval_context(ctx, var_map, param_map);
        jit_expr.evaluate(&jit_ctx)
    }

    pub fn clear(&mut self) {
        self.cache.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.cache.is_empty()
    }

    pub fn len(&self) -> usize {
        self.cache.len()
    }
}
