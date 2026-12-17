use crate::expression::Expr;
use std::f64::consts::PI;

pub struct JitOptimizer {
    pub enable_constant_folding: bool,
    pub enable_common_subexpr: bool,
}

impl Default for JitOptimizer {
    fn default() -> Self {
        Self::new()
    }
}

impl JitOptimizer {
    pub fn new() -> Self {
        Self {
            enable_constant_folding: true,
            enable_common_subexpr: true,
        }
    }

    pub fn optimize(&self, expr: &Expr) -> Expr {
        if self.enable_constant_folding && expr.check_limits().is_ok() {
            Self::constant_fold(expr)
        } else {
            expr.clone()
        }
    }

    fn constant_fold(expr: &Expr) -> Expr {
        match expr {
            Expr::Number(_) => expr.clone(),
            Expr::Parameter(_) => expr.clone(),
            Expr::Var(_) => expr.clone(),
            Expr::VoltageAt(_) => expr.clone(),
            Expr::CurrentAt(_) => expr.clone(),
            Expr::Neg(e) => {
                let folded = Self::constant_fold(e);
                if let Expr::Number(n) = folded {
                    Expr::Number(-n)
                } else {
                    Expr::Neg(Box::new(folded))
                }
            }
            Expr::Add(a, b) => {
                let a_folded = Self::constant_fold(a);
                let b_folded = Self::constant_fold(b);
                if let (Expr::Number(a_n), Expr::Number(b_n)) = (&a_folded, &b_folded) {
                    Expr::Number(a_n + b_n)
                } else {
                    Expr::Add(Box::new(a_folded), Box::new(b_folded))
                }
            }
            Expr::Sub(a, b) => {
                let a_folded = Self::constant_fold(a);
                let b_folded = Self::constant_fold(b);
                if let (Expr::Number(a_n), Expr::Number(b_n)) = (&a_folded, &b_folded) {
                    Expr::Number(a_n - b_n)
                } else {
                    Expr::Sub(Box::new(a_folded), Box::new(b_folded))
                }
            }
            Expr::Mul(a, b) => {
                let a_folded = Self::constant_fold(a);
                let b_folded = Self::constant_fold(b);
                if let (Expr::Number(a_n), Expr::Number(b_n)) = (&a_folded, &b_folded) {
                    Expr::Number(a_n * b_n)
                } else {
                    Expr::Mul(Box::new(a_folded), Box::new(b_folded))
                }
            }
            Expr::Div(a, b) => {
                let a_folded = Self::constant_fold(a);
                let b_folded = Self::constant_fold(b);
                if let (Expr::Number(a_n), Expr::Number(b_n)) = (&a_folded, &b_folded) {
                    if b_n.abs() > 1e-30 {
                        Expr::Number(a_n / b_n)
                    } else {
                        Expr::Div(Box::new(a_folded), Box::new(b_folded))
                    }
                } else {
                    Expr::Div(Box::new(a_folded), Box::new(b_folded))
                }
            }
            Expr::Pow(a, b) => {
                let a_folded = Self::constant_fold(a);
                let b_folded = Self::constant_fold(b);
                if let (Expr::Number(a_n), Expr::Number(b_n)) = (&a_folded, &b_folded) {
                    Expr::Number(a_n.powf(*b_n))
                } else {
                    Expr::Pow(Box::new(a_folded), Box::new(b_folded))
                }
            }
            Expr::Func(name, arg) => {
                let arg_folded = Self::constant_fold(arg);
                if let Expr::Number(n) = &arg_folded {
                    let result = match name.to_uppercase().as_str() {
                        "SIN" => n.sin(),
                        "COS" => n.cos(),
                        "TAN" => n.tan(),
                        "EXP" => n.exp(),
                        "LOG" | "LN" => n.ln(),
                        "LOG10" => n.log10(),
                        "SQRT" => n.sqrt(),
                        "ABS" => n.abs(),
                        "ATAN" => n.atan(),
                        "SINH" => n.sinh(),
                        "COSH" => n.cosh(),
                        "TANH" => n.tanh(),
                        "PI" => PI,
                        _ => return Expr::Func(name.clone(), Box::new(arg_folded)),
                    };
                    Expr::Number(result)
                } else {
                    Expr::Func(name.clone(), Box::new(arg_folded))
                }
            }
            Expr::Func2(name, arg1, arg2) => {
                let arg1_folded = Self::constant_fold(arg1);
                let arg2_folded = Self::constant_fold(arg2);
                if let (Expr::Number(a_n), Expr::Number(b_n)) = (&arg1_folded, &arg2_folded) {
                    let result = match name.to_uppercase().as_str() {
                        "MIN" => a_n.min(*b_n),
                        "MAX" => a_n.max(*b_n),
                        "ATAN2" => a_n.atan2(*b_n),
                        "PWR" => a_n.powf(*b_n),
                        "PWRS" => a_n.abs().powf(*b_n) * a_n.signum(),
                        _ => {
                            return Expr::Func2(
                                name.clone(),
                                Box::new(arg1_folded),
                                Box::new(arg2_folded),
                            )
                        }
                    };
                    Expr::Number(result)
                } else {
                    Expr::Func2(name.clone(), Box::new(arg1_folded), Box::new(arg2_folded))
                }
            }
            Expr::Func3(name, arg1, arg2, arg3) => Expr::Func3(
                name.clone(),
                Box::new(Self::constant_fold(arg1)),
                Box::new(Self::constant_fold(arg2)),
                Box::new(Self::constant_fold(arg3)),
            ),
        }
    }
}
