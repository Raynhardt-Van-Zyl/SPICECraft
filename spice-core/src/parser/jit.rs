mod cache;
mod context;
mod optimizer;

pub use cache::JitExpressionCache;
pub use context::JitEvalContext;
pub use optimizer::JitOptimizer;

use crate::expression::Expr;
use std::collections::HashMap;
use std::f64::consts::PI;

#[derive(Debug, Clone)]
pub enum JitOp {
    LoadConst(f64),
    LoadVar(usize),
    LoadParam(usize),
    LoadTime,
    Add,
    Sub,
    Mul,
    Div,
    Neg,
    Pow,
    Sin,
    Cos,
    Tan,
    Exp,
    Ln,
    Log10,
    Sqrt,
    Abs,
    Atan,
    Sinh,
    Cosh,
    Tanh,
    Min,
    Max,
    Atan2,
    Pwr,
    Pwrs,
    Dup,
    Swap,
}

pub struct JitCompiledExpr {
    ops: Vec<JitOp>,
    var_indices: HashMap<String, usize>,
    param_indices: HashMap<String, usize>,
}

impl JitCompiledExpr {
    pub fn compile(expr: &Expr) -> Self {
        let mut ops = Vec::new();
        let mut var_indices = HashMap::new();
        let mut param_indices = HashMap::new();
        let mut next_var_idx = 0;
        let mut next_param_idx = 0;

        Self::compile_expr(
            expr,
            &mut ops,
            &mut var_indices,
            &mut param_indices,
            &mut next_var_idx,
            &mut next_param_idx,
        );

        JitCompiledExpr {
            ops,
            var_indices,
            param_indices,
        }
    }

    fn compile_expr(
        expr: &Expr,
        ops: &mut Vec<JitOp>,
        var_indices: &mut HashMap<String, usize>,
        param_indices: &mut HashMap<String, usize>,
        next_var_idx: &mut usize,
        next_param_idx: &mut usize,
    ) {
        match expr {
            Expr::Number(n) => {
                ops.push(JitOp::LoadConst(*n));
            }
            Expr::Parameter(name) => {
                let n = name.to_uppercase();
                if n == "TIME" {
                    ops.push(JitOp::LoadTime);
                } else if let Some(&idx) = param_indices.get(&n) {
                    ops.push(JitOp::LoadParam(idx));
                } else {
                    let idx = *next_param_idx;
                    *next_param_idx += 1;
                    param_indices.insert(n.clone(), idx);
                    ops.push(JitOp::LoadParam(idx));
                }
            }
            Expr::Var(name) => {
                let n = name.to_uppercase();
                if let Some(&idx) = var_indices.get(&n) {
                    ops.push(JitOp::LoadVar(idx));
                } else {
                    let idx = *next_var_idx;
                    *next_var_idx += 1;
                    var_indices.insert(n.clone(), idx);
                    ops.push(JitOp::LoadVar(idx));
                }
            }
            Expr::VoltageAt(node) => {
                let n = node.to_uppercase();
                if let Some(&idx) = var_indices.get(&n) {
                    ops.push(JitOp::LoadVar(idx));
                } else {
                    let idx = *next_var_idx;
                    *next_var_idx += 1;
                    var_indices.insert(n.clone(), idx);
                    ops.push(JitOp::LoadVar(idx));
                }
            }
            Expr::CurrentAt(source) => {
                let n = source.to_uppercase();
                if let Some(&idx) = var_indices.get(&n) {
                    ops.push(JitOp::LoadVar(idx));
                } else {
                    let idx = *next_var_idx;
                    *next_var_idx += 1;
                    var_indices.insert(n.clone(), idx);
                    ops.push(JitOp::LoadVar(idx));
                }
            }
            Expr::Neg(e) => {
                Self::compile_expr(
                    e,
                    ops,
                    var_indices,
                    param_indices,
                    next_var_idx,
                    next_param_idx,
                );
                ops.push(JitOp::Neg);
            }
            Expr::Add(a, b) => {
                Self::compile_expr(
                    a,
                    ops,
                    var_indices,
                    param_indices,
                    next_var_idx,
                    next_param_idx,
                );
                Self::compile_expr(
                    b,
                    ops,
                    var_indices,
                    param_indices,
                    next_var_idx,
                    next_param_idx,
                );
                ops.push(JitOp::Add);
            }
            Expr::Sub(a, b) => {
                Self::compile_expr(
                    a,
                    ops,
                    var_indices,
                    param_indices,
                    next_var_idx,
                    next_param_idx,
                );
                Self::compile_expr(
                    b,
                    ops,
                    var_indices,
                    param_indices,
                    next_var_idx,
                    next_param_idx,
                );
                ops.push(JitOp::Sub);
            }
            Expr::Mul(a, b) => {
                Self::compile_expr(
                    a,
                    ops,
                    var_indices,
                    param_indices,
                    next_var_idx,
                    next_param_idx,
                );
                Self::compile_expr(
                    b,
                    ops,
                    var_indices,
                    param_indices,
                    next_var_idx,
                    next_param_idx,
                );
                ops.push(JitOp::Mul);
            }
            Expr::Div(a, b) => {
                Self::compile_expr(
                    a,
                    ops,
                    var_indices,
                    param_indices,
                    next_var_idx,
                    next_param_idx,
                );
                Self::compile_expr(
                    b,
                    ops,
                    var_indices,
                    param_indices,
                    next_var_idx,
                    next_param_idx,
                );
                ops.push(JitOp::Div);
            }
            Expr::Pow(a, b) => {
                Self::compile_expr(
                    a,
                    ops,
                    var_indices,
                    param_indices,
                    next_var_idx,
                    next_param_idx,
                );
                Self::compile_expr(
                    b,
                    ops,
                    var_indices,
                    param_indices,
                    next_var_idx,
                    next_param_idx,
                );
                ops.push(JitOp::Pow);
            }
            Expr::Func(name, arg) => {
                Self::compile_expr(
                    arg,
                    ops,
                    var_indices,
                    param_indices,
                    next_var_idx,
                    next_param_idx,
                );
                match name.to_uppercase().as_str() {
                    "SIN" => ops.push(JitOp::Sin),
                    "COS" => ops.push(JitOp::Cos),
                    "TAN" => ops.push(JitOp::Tan),
                    "EXP" => ops.push(JitOp::Exp),
                    "LOG" | "LN" => ops.push(JitOp::Ln),
                    "LOG10" => ops.push(JitOp::Log10),
                    "SQRT" => ops.push(JitOp::Sqrt),
                    "ABS" => ops.push(JitOp::Abs),
                    "ATAN" => ops.push(JitOp::Atan),
                    "SINH" => ops.push(JitOp::Sinh),
                    "COSH" => ops.push(JitOp::Cosh),
                    "TANH" => ops.push(JitOp::Tanh),
                    "MIN" => ops.push(JitOp::Min),
                    "MAX" => ops.push(JitOp::Max),
                    "PI" => {
                        ops.push(JitOp::LoadConst(PI));
                    }
                    _ => {}
                }
            }
            Expr::Func2(name, arg1, arg2) => {
                Self::compile_expr(
                    arg1,
                    ops,
                    var_indices,
                    param_indices,
                    next_var_idx,
                    next_param_idx,
                );
                Self::compile_expr(
                    arg2,
                    ops,
                    var_indices,
                    param_indices,
                    next_var_idx,
                    next_param_idx,
                );
                match name.to_uppercase().as_str() {
                    "MIN" => ops.push(JitOp::Min),
                    "MAX" => ops.push(JitOp::Max),
                    "ATAN2" => ops.push(JitOp::Atan2),
                    "PWR" => ops.push(JitOp::Pwr),
                    "PWRS" => ops.push(JitOp::Pwrs),
                    _ => {}
                }
            }
            Expr::Func3(_, _, _, _) => {}
        }
    }

    pub fn evaluate(&self, ctx: &JitEvalContext) -> Option<f64> {
        let mut stack: Vec<f64> = Vec::with_capacity(16);

        for op in &self.ops {
            match op {
                JitOp::LoadConst(n) => stack.push(*n),
                JitOp::LoadVar(idx) => {
                    if let Some(&v) = ctx.variables.get(*idx) {
                        stack.push(v);
                    } else {
                        return None;
                    }
                }
                JitOp::LoadParam(idx) => {
                    if let Some(&p) = ctx.params.get(*idx) {
                        stack.push(p);
                    } else {
                        stack.push(0.0);
                    }
                }
                JitOp::LoadTime => stack.push(ctx.time),
                JitOp::Add => {
                    if let (Some(b), Some(a)) = (stack.pop(), stack.pop()) {
                        stack.push(a + b);
                    } else {
                        return None;
                    }
                }
                JitOp::Sub => {
                    if let (Some(b), Some(a)) = (stack.pop(), stack.pop()) {
                        stack.push(a - b);
                    } else {
                        return None;
                    }
                }
                JitOp::Mul => {
                    if let (Some(b), Some(a)) = (stack.pop(), stack.pop()) {
                        stack.push(a * b);
                    } else {
                        return None;
                    }
                }
                JitOp::Div => {
                    if let (Some(b), Some(a)) = (stack.pop(), stack.pop()) {
                        if b.abs() < 1e-30 {
                            return None;
                        }
                        stack.push(a / b);
                    } else {
                        return None;
                    }
                }
                JitOp::Neg => {
                    if let Some(v) = stack.pop() {
                        stack.push(-v);
                    } else {
                        return None;
                    }
                }
                JitOp::Pow => {
                    if let (Some(b), Some(a)) = (stack.pop(), stack.pop()) {
                        stack.push(a.powf(b));
                    } else {
                        return None;
                    }
                }
                JitOp::Sin => {
                    if let Some(v) = stack.pop() {
                        stack.push(v.sin());
                    } else {
                        return None;
                    }
                }
                JitOp::Cos => {
                    if let Some(v) = stack.pop() {
                        stack.push(v.cos());
                    } else {
                        return None;
                    }
                }
                JitOp::Tan => {
                    if let Some(v) = stack.pop() {
                        stack.push(v.tan());
                    } else {
                        return None;
                    }
                }
                JitOp::Exp => {
                    if let Some(v) = stack.pop() {
                        stack.push(v.exp());
                    } else {
                        return None;
                    }
                }
                JitOp::Ln => {
                    if let Some(v) = stack.pop() {
                        stack.push(v.ln());
                    } else {
                        return None;
                    }
                }
                JitOp::Log10 => {
                    if let Some(v) = stack.pop() {
                        stack.push(v.log10());
                    } else {
                        return None;
                    }
                }
                JitOp::Sqrt => {
                    if let Some(v) = stack.pop() {
                        stack.push(v.sqrt());
                    } else {
                        return None;
                    }
                }
                JitOp::Abs => {
                    if let Some(v) = stack.pop() {
                        stack.push(v.abs());
                    } else {
                        return None;
                    }
                }
                JitOp::Atan => {
                    if let Some(v) = stack.pop() {
                        stack.push(v.atan());
                    } else {
                        return None;
                    }
                }
                JitOp::Sinh => {
                    if let Some(v) = stack.pop() {
                        stack.push(v.sinh());
                    } else {
                        return None;
                    }
                }
                JitOp::Cosh => {
                    if let Some(v) = stack.pop() {
                        stack.push(v.cosh());
                    } else {
                        return None;
                    }
                }
                JitOp::Tanh => {
                    if let Some(v) = stack.pop() {
                        stack.push(v.tanh());
                    } else {
                        return None;
                    }
                }
                JitOp::Min => {
                    if let (Some(b), Some(a)) = (stack.pop(), stack.pop()) {
                        stack.push(a.min(b));
                    } else {
                        return None;
                    }
                }
                JitOp::Max => {
                    if let (Some(b), Some(a)) = (stack.pop(), stack.pop()) {
                        stack.push(a.max(b));
                    } else {
                        return None;
                    }
                }
                JitOp::Atan2 => {
                    if let (Some(b), Some(a)) = (stack.pop(), stack.pop()) {
                        stack.push(a.atan2(b));
                    } else {
                        return None;
                    }
                }
                JitOp::Pwr => {
                    if let (Some(b), Some(a)) = (stack.pop(), stack.pop()) {
                        stack.push(a.powf(b));
                    } else {
                        return None;
                    }
                }
                JitOp::Pwrs => {
                    if let (Some(b), Some(a)) = (stack.pop(), stack.pop()) {
                        stack.push(a.abs().powf(b) * a.signum());
                    } else {
                        return None;
                    }
                }
                JitOp::Dup => {
                    if let Some(v) = stack.last().copied() {
                        stack.push(v);
                    } else {
                        return None;
                    }
                }
                JitOp::Swap => {
                    if stack.len() >= 2 {
                        let len = stack.len();
                        stack.swap(len - 1, len - 2);
                    } else {
                        return None;
                    }
                }
            }
        }

        stack.pop()
    }

    pub fn num_ops(&self) -> usize {
        self.ops.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::expression::EvalContext;
    use crate::expression::ExpressionParser;

    #[test]
    fn test_jit_compile_simple() {
        let expr = Expr::Add(Box::new(Expr::Number(1.0)), Box::new(Expr::Number(2.0)));
        let compiled = JitCompiledExpr::compile(&expr);
        let ctx = JitEvalContext::new();
        assert_eq!(compiled.evaluate(&ctx), Some(3.0));
    }

    #[test]
    fn test_jit_compile_with_vars() {
        let mut ctx = EvalContext::new();
        ctx = ctx.with_node_voltage("V1", 5.0);

        let expr = Expr::Add(
            Box::new(Expr::VoltageAt("V1".to_string())),
            Box::new(Expr::Number(3.0)),
        );
        let compiled = JitCompiledExpr::compile(&expr);
        let var_map = &compiled.var_indices;
        let param_map = &compiled.param_indices;
        let jit_ctx = JitEvalContext::from_eval_context(&ctx, var_map, param_map);

        assert_eq!(compiled.evaluate(&jit_ctx), Some(8.0));
    }

    #[test]
    fn test_jit_compile_expression() {
        let expr = Expr::Add(
            Box::new(Expr::Mul(
                Box::new(Expr::VoltageAt("IN".to_string())),
                Box::new(Expr::Number(2.0)),
            )),
            Box::new(Expr::Number(3.0)),
        );
        let compiled = JitCompiledExpr::compile(&expr);
        let mut ctx = EvalContext::new();
        ctx = ctx.with_node_voltage("IN", 5.0);
        let var_map = &compiled.var_indices;
        let param_map = &compiled.param_indices;
        let jit_ctx = JitEvalContext::from_eval_context(&ctx, var_map, param_map);

        let result = compiled.evaluate(&jit_ctx);
        assert_eq!(result, Some(13.0));
    }

    #[test]
    fn test_constant_folding() {
        let optimizer = JitOptimizer::new();
        let expr = Expr::Add(
            Box::new(Expr::Number(1.0)),
            Box::new(Expr::Mul(
                Box::new(Expr::Number(2.0)),
                Box::new(Expr::Number(3.0)),
            )),
        );
        let optimized = optimizer.optimize(&expr);
        if let Expr::Number(n) = optimized {
            assert_eq!(n, 7.0);
        }
    }

    #[test]
    fn test_expression_cache() {
        let mut cache = JitExpressionCache::new();
        let expr_str = "V(in) * 2";
        let mut parser = ExpressionParser::new(expr_str);

        if let Some(expr) = parser.parse() {
            let jit1 = cache.get_or_compile(&expr);
            let ptr1 = jit1 as *const _;
            let _ = jit1;
            let jit2 = cache.get_or_compile(&expr);
            let ptr2 = jit2 as *const _;
            assert_eq!(ptr1, ptr2);
        }
    }
}
