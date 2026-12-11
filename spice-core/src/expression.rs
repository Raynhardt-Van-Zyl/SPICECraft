use std::collections::HashMap;
use std::f64::consts::PI;

#[derive(Debug, Clone)]
pub enum Expr {
    Number(f64),
    Parameter(String),
    Neg(Box<Expr>),
    Add(Box<Expr>, Box<Expr>),
    Sub(Box<Expr>, Box<Expr>),
    Mul(Box<Expr>, Box<Expr>),
    Div(Box<Expr>, Box<Expr>),
    Pow(Box<Expr>, Box<Expr>),
    Func(String, Box<Expr>),
    Func2(String, Box<Expr>, Box<Expr>),
    Func3(String, Box<Expr>, Box<Expr>, Box<Expr>),
    Var(String),
    VoltageAt(String),
    CurrentAt(String),
}

#[derive(Debug, Clone, Default)]
pub struct EvalContext {
    pub time: f64,
    pub node_voltages: HashMap<String, f64>,
    pub branch_currents: HashMap<String, f64>,
    pub params: HashMap<String, f64>,
}

impl EvalContext {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_time(mut self, time: f64) -> Self {
        self.time = time;
        self
    }

    pub fn with_node_voltage(mut self, node: &str, voltage: f64) -> Self {
        self.node_voltages.insert(node.to_uppercase(), voltage);
        self
    }

    pub fn with_param(mut self, name: &str, value: f64) -> Self {
        self.params.insert(name.to_uppercase(), value);
        self
    }

    pub fn with_branch_current(mut self, source: &str, current: f64) -> Self {
        self.branch_currents.insert(source.to_uppercase(), current);
        self
    }
}

impl Expr {
    pub fn evaluate(&self, ctx: &EvalContext) -> Option<f64> {
        match self {
            Expr::Number(n) => Some(*n),
            Expr::Parameter(name) => {
                let n = name.to_uppercase();
                if n == "TIME" {
                    Some(ctx.time)
                } else if let Some(&val) = ctx.params.get(&n) {
                    Some(val)
                } else {
                    ctx.node_voltages.get(&n).copied()
                }
            }
            Expr::Neg(e) => e.evaluate(ctx).map(|v| -v),
            Expr::Add(a, b) => {
                let a_val = a.evaluate(ctx)?;
                let b_val = b.evaluate(ctx)?;
                Some(a_val + b_val)
            }
            Expr::Sub(a, b) => {
                let a_val = a.evaluate(ctx)?;
                let b_val = b.evaluate(ctx)?;
                Some(a_val - b_val)
            }
            Expr::Mul(a, b) => {
                let a_val = a.evaluate(ctx)?;
                let b_val = b.evaluate(ctx)?;
                Some(a_val * b_val)
            }
            Expr::Div(a, b) => {
                let a_val = a.evaluate(ctx)?;
                let b_val = b.evaluate(ctx)?;
                if b_val.abs() < 1e-30 {
                    return None;
                }
                Some(a_val / b_val)
            }
            Expr::Pow(a, b) => {
                let a_val = a.evaluate(ctx)?;
                let b_val = b.evaluate(ctx)?;
                Some(a_val.powf(b_val))
            }
            Expr::Func(name, arg) => {
                let arg_val = arg.evaluate(ctx)?;
                match name.to_uppercase().as_str() {
                    "SIN" => Some(arg_val.sin()),
                    "COS" => Some(arg_val.cos()),
                    "TAN" => Some(arg_val.tan()),
                    "EXP" => Some(arg_val.exp()),
                    "LOG" | "LN" => Some(arg_val.ln()),
                    "LOG10" => Some(arg_val.log10()),
                    "SQRT" => Some(arg_val.sqrt()),
                    "ABS" => Some(arg_val.abs()),
                    "ATAN" => Some(arg_val.atan()),
                    "SINH" => Some(arg_val.sinh()),
                    "COSH" => Some(arg_val.cosh()),
                    "TANH" => Some(arg_val.tanh()),
                    "PI" => Some(PI),
                    "TIME" => Some(ctx.time),
                    "V" => {
                        let node_name = match **arg {
                            Expr::Var(ref n) => n.clone(),
                            Expr::Parameter(ref n) => n.clone(),
                            _ => return None,
                        };
                        ctx.node_voltages.get(&node_name.to_uppercase()).copied()
                    }
                    "I" => {
                        let source_name = match **arg {
                            Expr::Var(ref n) => n.clone(),
                            Expr::Parameter(ref n) => n.clone(),
                            _ => return None,
                        };
                        ctx.branch_currents
                            .get(&source_name.to_uppercase())
                            .copied()
                    }
                    _ => None,
                }
            }
            Expr::VoltageAt(node) => ctx.node_voltages.get(&node.to_uppercase()).copied(),
            Expr::CurrentAt(source) => ctx.branch_currents.get(&source.to_uppercase()).copied(),
            Expr::Func2(name, arg1, arg2) => {
                let arg1_val = arg1.evaluate(ctx)?;
                let arg2_val = arg2.evaluate(ctx)?;
                match name.to_uppercase().as_str() {
                    "MIN" => Some(arg1_val.min(arg2_val)),
                    "MAX" => Some(arg1_val.max(arg2_val)),
                    "ATAN2" => Some(arg1_val.atan2(arg2_val)),
                    "PWR" => Some(arg1_val.powf(arg2_val)),
                    "PWRS" => Some(arg1_val.abs().powf(arg2_val) * arg1_val.signum()),
                    _ => None,
                }
            }
            Expr::Func3(name, arg1, arg2, arg3) => {
                let arg1_val = arg1.evaluate(ctx)?;
                let arg2_val = arg2.evaluate(ctx)?;
                let arg3_val = arg3.evaluate(ctx)?;
                match name.to_uppercase().as_str() {
                    "IF" => Some(if arg1_val != 0.0 { arg2_val } else { arg3_val }),
                    "TABLE" => Some(arg2_val),
                    _ => None,
                }
            }
            Expr::Var(name) => {
                let n = name.to_uppercase();
                if n == "TIME" {
                    Some(ctx.time)
                } else {
                    ctx.node_voltages.get(&n).copied()
                }
            }
        }
    }
}

pub struct ExpressionParser {
    pos: usize,
    input: Vec<char>,
}

impl ExpressionParser {
    pub fn new(expr: &str) -> Self {
        Self {
            pos: 0,
            input: expr.chars().collect(),
        }
    }

    pub fn parse(&mut self) -> Option<Expr> {
        self.skip_whitespace();
        if self.pos >= self.input.len() {
            return None;
        }
        self.parse_additive()
    }

    fn skip_whitespace(&mut self) {
        while self.pos < self.input.len() && self.input[self.pos].is_whitespace() {
            self.pos += 1;
        }
    }

    fn peek(&self) -> Option<char> {
        self.input.get(self.pos).copied()
    }

    fn advance(&mut self) -> Option<char> {
        if self.pos < self.input.len() {
            let c = self.input[self.pos];
            self.pos += 1;
            Some(c)
        } else {
            None
        }
    }

    fn parse_additive(&mut self) -> Option<Expr> {
        let mut left = self.parse_multiplicative()?;

        loop {
            self.skip_whitespace();
            match self.peek() {
                Some('+') => {
                    self.advance();
                    let right = self.parse_multiplicative()?;
                    left = Expr::Add(Box::new(left), Box::new(right));
                }
                Some('-') => {
                    self.advance();
                    let right = self.parse_multiplicative()?;
                    left = Expr::Sub(Box::new(left), Box::new(right));
                }
                _ => break,
            }
        }

        Some(left)
    }

    fn parse_multiplicative(&mut self) -> Option<Expr> {
        let mut left = self.parse_power()?;

        loop {
            self.skip_whitespace();
            match self.peek() {
                Some('*') => {
                    self.advance();
                    let right = self.parse_power()?;
                    left = Expr::Mul(Box::new(left), Box::new(right));
                }
                Some('/') => {
                    self.advance();
                    let right = self.parse_power()?;
                    left = Expr::Div(Box::new(left), Box::new(right));
                }
                _ => break,
            }
        }

        Some(left)
    }

    fn parse_power(&mut self) -> Option<Expr> {
        let left = self.parse_unary()?;

        self.skip_whitespace();
        if self.peek() == Some('^') {
            self.advance();
            let right = self.parse_power()?;
            return Some(Expr::Pow(Box::new(left), Box::new(right)));
        }

        Some(left)
    }

    fn parse_unary(&mut self) -> Option<Expr> {
        self.skip_whitespace();
        if self.peek() == Some('-') {
            self.advance();
            let expr = self.parse_unary()?;
            return Some(Expr::Neg(Box::new(expr)));
        }
        if self.peek() == Some('+') {
            self.advance();
            return self.parse_unary();
        }
        self.parse_primary()
    }

    fn parse_primary(&mut self) -> Option<Expr> {
        self.skip_whitespace();

        match self.peek() {
            Some('(') => {
                self.advance();
                let expr = self.parse_additive()?;
                self.skip_whitespace();
                if self.peek() == Some(')') {
                    self.advance();
                }
                Some(expr)
            }
            Some('{') => {
                self.advance();
                let expr = self.parse_additive()?;
                self.skip_whitespace();
                if self.peek() == Some('}') {
                    self.advance();
                }
                Some(expr)
            }
            Some(c) if c.is_ascii_digit() => self.parse_number(),
            Some(c) if c.is_alphabetic() || c == '_' || c == '\'' || c == '[' || c == ']' => {
                self.parse_identifier_or_func()
            }
            _ => None,
        }
    }

    fn parse_number(&mut self) -> Option<Expr> {
        let mut num_str = String::new();
        let mut has_dot = false;
        let mut has_exp = false;

        while let Some(c) = self.peek() {
            if c.is_ascii_digit() {
                num_str.push(c);
                self.advance();
            } else if c == '.' && !has_dot {
                num_str.push(c);
                has_dot = true;
                self.advance();
            } else if (c == 'e' || c == 'E') && !has_exp {
                num_str.push(c);
                has_exp = true;
                self.advance();
                if let Some(sign) = self.peek() {
                    if sign == '+' || sign == '-' {
                        num_str.push(sign);
                        self.advance();
                    }
                }
            } else if c == 'k'
                || c == 'K'
                || c == 'm'
                || c == 'u'
                || c == 'U'
                || c == 'n'
                || c == 'N'
                || c == 'p'
                || c == 'P'
                || c == 'f'
                || c == 'F'
                || c == 'g'
                || c == 'G'
            {
                let multiplier = match c.to_ascii_lowercase() {
                    'k' => 1e3,
                    'm' => 1e-3,
                    'u' => 1e-6,
                    'n' => 1e-9,
                    'p' => 1e-12,
                    'f' => 1e-15,
                    'g' => 1e9,
                    _ => 1.0,
                };
                self.advance();
                if let Ok(num) = num_str.parse::<f64>() {
                    return Some(Expr::Number(num * multiplier));
                }
                return None;
            } else {
                break;
            }
        }

        num_str.parse::<f64>().ok().map(Expr::Number)
    }

    fn parse_identifier_or_func(&mut self) -> Option<Expr> {
        let mut name = String::new();

        while let Some(c) = self.peek() {
            if c.is_alphanumeric() || c == '_' || c == '\'' || c == '[' || c == ']' || c == '$' {
                name.push(c);
                self.advance();
            } else {
                break;
            }
        }

        self.skip_whitespace();

        if self.peek() == Some('(') {
            self.advance();
            let arg1 = self.parse_additive()?;
            self.skip_whitespace();
            if self.peek() == Some(')') {
                self.advance();
                return Some(Expr::Func(name.to_uppercase(), Box::new(arg1)));
            }
            if self.peek() == Some(',') {
                self.advance();
                let arg2 = self.parse_additive()?;
                self.skip_whitespace();
                if self.peek() == Some(')') {
                    self.advance();
                    return Some(Expr::Func2(
                        name.to_uppercase(),
                        Box::new(arg1),
                        Box::new(arg2),
                    ));
                }
                if self.peek() == Some(',') {
                    self.advance();
                    let arg3 = self.parse_additive()?;
                    self.skip_whitespace();
                    if self.peek() == Some(')') {
                        self.advance();
                        return Some(Expr::Func3(
                            name.to_uppercase(),
                            Box::new(arg1),
                            Box::new(arg2),
                            Box::new(arg3),
                        ));
                    }
                }
            }
            return Some(Expr::Func(name.to_uppercase(), Box::new(arg1)));
        }

        if name.chars().all(|c| c.is_numeric() || c == '.' || c == '_') {
            if let Ok(num) = name.parse::<f64>() {
                return Some(Expr::Number(num));
            }
        }

        if Self::is_parameter_name(&name) {
            return Some(Expr::Parameter(name.to_uppercase()));
        }

        Some(Expr::Var(name.to_uppercase()))
    }

    fn is_parameter_name(name: &str) -> bool {
        if name.is_empty() {
            return false;
        }
        let first = name.chars().next().unwrap();
        first.is_alphabetic() && name.chars().all(|c| c.is_alphanumeric() || c == '_')
    }
}

pub fn parse_behavioral_expr(s: &str) -> Option<Expr> {
    let mut parser = ExpressionParser::new(s);
    parser.parse()
}

pub fn parse_parameter_value(s: &str) -> Option<f64> {
    let parser = &mut ExpressionParser::new(s);
    if let Some(expr) = parser.parse() {
        expr.evaluate(&EvalContext::default())
    } else {
        s.parse::<f64>().ok()
    }
}

pub fn evaluate_with_params(s: &str, params: &HashMap<String, f64>) -> Option<f64> {
    let parser = &mut ExpressionParser::new(s);
    if let Some(expr) = parser.parse() {
        let mut ctx = EvalContext::default();
        ctx.params = params.clone();
        expr.evaluate(&ctx)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_time_variable() {
        let ctx = EvalContext::new().with_time(1.5);
        let expr = parse_behavioral_expr("TIME").unwrap();
        assert!((expr.evaluate(&ctx).unwrap() - 1.5).abs() < 1e-9);
    }

    #[test]
    fn test_node_voltage() {
        let ctx = EvalContext::new()
            .with_time(0.0)
            .with_node_voltage("OUT", 2.5);
        let expr = parse_behavioral_expr("V(OUT)").unwrap();
        assert!((expr.evaluate(&ctx).unwrap() - 2.5).abs() < 1e-9);
    }

    #[test]
    fn test_sine_with_time() {
        let ctx = EvalContext::new().with_time(0.5);
        let expr = parse_behavioral_expr("SIN(TIME)").unwrap();
        assert!((expr.evaluate(&ctx).unwrap() - 0.4794255386).abs() < 1e-6);
    }

    #[test]
    fn test_if_function() {
        let ctx = EvalContext::new();
        let expr = parse_behavioral_expr("IF(1, 5, 10)").unwrap();
        assert!((expr.evaluate(&ctx).unwrap() - 5.0).abs() < 1e-9);
        let expr2 = parse_behavioral_expr("IF(0, 5, 10)").unwrap();
        assert!((expr2.evaluate(&ctx).unwrap() - 10.0).abs() < 1e-9);
    }

    #[test]
    fn test_expression_with_params() {
        let ctx = EvalContext::new().with_time(0.0).with_param("R", 1e3);
        let expr = parse_behavioral_expr("R * 2").unwrap();
        assert!((expr.evaluate(&ctx).unwrap() - 2000.0).abs() < 1e-9);
    }
}
