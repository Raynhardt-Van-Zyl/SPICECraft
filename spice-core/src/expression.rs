pub(crate) mod affine;
mod limits;

pub use limits::{ExpressionLimit, MAX_EXPRESSION_DEPTH, MAX_EXPRESSION_NODES};

use std::collections::HashMap;
use std::f64::consts::PI;

#[derive(Debug)]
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
    pub(crate) fn validate_behavioral(&self, params: &HashMap<String, f64>) -> Result<(), String> {
        self.check_limits().map_err(|error| error.to_string())?;
        let ctx = EvalContext {
            params: params.clone(),
            ..EvalContext::default()
        };
        if !self.requires_runtime_values(&ctx)? {
            self.validate_constant(&ctx)?;
        }
        Ok(())
    }

    fn validate_constant(&self, ctx: &EvalContext) -> Result<(), String> {
        self.evaluate(ctx)
            .filter(|value| value.is_finite())
            .map(|_| ())
            .ok_or_else(|| "constant expression has no finite value".into())
    }

    pub(crate) fn evaluate_constant(&self, ctx: &EvalContext) -> Result<f64, String> {
        self.check_limits().map_err(|error| error.to_string())?;
        if self.requires_runtime_values(ctx)? {
            return Err("constant expression cannot use time or circuit references".into());
        }
        self.evaluate_bounded(ctx)
            .filter(|v| v.is_finite())
            .ok_or_else(|| "constant expression has no finite value".into())
    }

    fn requires_runtime_values(&self, ctx: &EvalContext) -> Result<bool, String> {
        match self {
            Expr::Number(value) if value.is_finite() => Ok(false),
            Expr::Number(_) => Err("numeric literal has no finite value".into()),
            Expr::Parameter(name) | Expr::Var(name) if name == "TIME" => Ok(true),
            Expr::Parameter(name) | Expr::Var(name) => match ctx.params.get(name) {
                Some(value) if value.is_finite() => Ok(false),
                Some(_) => Err(format!("global parameter '{name}' has no finite value")),
                None => Err(format!("unknown global parameter '{name}'")),
            },
            Expr::VoltageAt(_) | Expr::CurrentAt(_) => Ok(true),
            Expr::Neg(arg) => arg.requires_runtime_values(ctx),
            Expr::Add(left, right)
            | Expr::Sub(left, right)
            | Expr::Mul(left, right)
            | Expr::Div(left, right)
            | Expr::Pow(left, right) => Self::validate_terms([left, right], ctx, false),
            Expr::Func(name, arg) => {
                match name.as_str() {
                    "SIN" | "COS" | "TAN" | "EXP" | "LOG" | "LN" | "LOG10" | "SQRT" | "ABS"
                    | "ATAN" | "SINH" | "COSH" | "TANH" | "PI" | "TIME" => {}
                    _ => return Err(format!("unsupported function '{name}' with one argument")),
                }
                Self::validate_terms([arg], ctx, name == "TIME")
            }
            Expr::Func2(name, first, second) => match name.as_str() {
                "MIN" | "MAX" | "ATAN2" | "PWR" | "PWRS" => {
                    Self::validate_terms([first, second], ctx, false)
                }
                _ => Err(format!("unsupported function '{name}' with two arguments")),
            },
            Expr::Func3(name, first, second, third) => match name.as_str() {
                "IF" | "TABLE" => Self::validate_terms([first, second, third], ctx, false),
                _ => Err(format!(
                    "unsupported function '{name}' with three arguments"
                )),
            },
        }
    }

    fn validate_terms<const N: usize>(
        terms: [&Expr; N],
        ctx: &EvalContext,
        mut runtime: bool,
    ) -> Result<bool, String> {
        let mut constants = [None; N];
        for (term, constant) in terms.into_iter().zip(&mut constants) {
            if term.requires_runtime_values(ctx)? {
                runtime = true;
            } else {
                *constant = Some(term);
            }
        }
        // A runtime parent cannot evaluate its whole expression during assembly.
        if runtime {
            for term in constants.into_iter().flatten() {
                term.validate_constant(ctx)?;
            }
        }
        Ok(runtime)
    }

    pub(crate) fn bind_circuit_references(
        &mut self,
        node: &mut impl FnMut(&str) -> String,
        branch: &mut impl FnMut(&str) -> String,
    ) {
        match self {
            Expr::VoltageAt(name) => *name = node(name),
            Expr::CurrentAt(name) => *name = branch(name),
            Expr::Neg(arg) | Expr::Func(_, arg) => arg.bind_circuit_references(node, branch),
            Expr::Add(left, right)
            | Expr::Sub(left, right)
            | Expr::Mul(left, right)
            | Expr::Div(left, right)
            | Expr::Pow(left, right)
            | Expr::Func2(_, left, right) => {
                left.bind_circuit_references(node, branch);
                right.bind_circuit_references(node, branch);
            }
            Expr::Func3(_, first, second, third) => {
                first.bind_circuit_references(node, branch);
                second.bind_circuit_references(node, branch);
                third.bind_circuit_references(node, branch);
            }
            Expr::Number(_) | Expr::Parameter(_) | Expr::Var(_) => {}
        }
    }

    pub fn evaluate(&self, ctx: &EvalContext) -> Option<f64> {
        self.check_limits().ok()?;
        self.evaluate_bounded(ctx)
    }

    fn evaluate_bounded(&self, ctx: &EvalContext) -> Option<f64> {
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
            Expr::Neg(e) => e.evaluate_bounded(ctx).map(|v| -v),
            Expr::Add(a, b) => {
                let a_val = a.evaluate_bounded(ctx)?;
                let b_val = b.evaluate_bounded(ctx)?;
                Some(a_val + b_val)
            }
            Expr::Sub(a, b) => {
                let a_val = a.evaluate_bounded(ctx)?;
                let b_val = b.evaluate_bounded(ctx)?;
                Some(a_val - b_val)
            }
            Expr::Mul(a, b) => {
                let a_val = a.evaluate_bounded(ctx)?;
                let b_val = b.evaluate_bounded(ctx)?;
                Some(a_val * b_val)
            }
            Expr::Div(a, b) => {
                let a_val = a.evaluate_bounded(ctx)?;
                let b_val = b.evaluate_bounded(ctx)?;
                if b_val.abs() < 1e-30 {
                    return None;
                }
                Some(a_val / b_val)
            }
            Expr::Pow(a, b) => {
                let a_val = a.evaluate_bounded(ctx)?;
                let b_val = b.evaluate_bounded(ctx)?;
                Some(a_val.powf(b_val))
            }
            Expr::Func(name, arg) => {
                let arg_val = arg.evaluate_bounded(ctx)?;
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
                let arg1_val = arg1.evaluate_bounded(ctx)?;
                let arg2_val = arg2.evaluate_bounded(ctx)?;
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
                let arg1_val = arg1.evaluate_bounded(ctx)?;
                let arg2_val = arg2.evaluate_bounded(ctx)?;
                let arg3_val = arg3.evaluate_bounded(ctx)?;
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

/// Returns the suffix's floating-point factor and exact base-10 exponent.
pub(crate) fn spice_scale(suffix: impl Iterator<Item = char>) -> (f64, i32) {
    // SPICE ignores unit letters that follow the scale suffix.
    let mut suffix = suffix.map(|letter| letter.to_ascii_lowercase());
    match (suffix.next(), suffix.next(), suffix.next()) {
        (Some('m'), Some('e'), Some('g')) => (1e6, 6),
        (Some('t'), _, _) => (1e12, 12),
        (Some('g'), _, _) => (1e9, 9),
        (Some('k'), _, _) => (1e3, 3),
        (Some('m'), _, _) => (1e-3, -3),
        (Some('u'), _, _) => (1e-6, -6),
        (Some('n'), _, _) => (1e-9, -9),
        (Some('p'), _, _) => (1e-12, -12),
        (Some('f'), _, _) => (1e-15, -15),
        _ => (1.0, 0),
    }
}

pub struct ExpressionParser {
    pos: usize,
    input: Vec<char>,
    behavioral: bool,
    nesting: usize,
    nodes: usize,
    limit: Option<ExpressionLimit>,
}

impl ExpressionParser {
    pub fn new(expr: &str) -> Self {
        Self {
            pos: 0,
            input: expr.chars().collect(),
            behavioral: false,
            nesting: 0,
            nodes: 0,
            limit: None,
        }
    }

    pub fn parse(&mut self) -> Option<Expr> {
        self.skip_whitespace();
        if self.pos >= self.input.len() {
            return None;
        }
        self.nodes = 0;
        self.limit = None;
        let expression = self.parse_additive()?;
        // Iterative left-associative parsing can create deep trees without
        // increasing the recursive syntax depth.
        if let Err(limit) = expression.check_limits() {
            self.limit = Some(limit);
            return None;
        }
        Some(expression)
    }

    fn nested(&mut self, parse: fn(&mut Self) -> Option<Expr>) -> Option<Expr> {
        if self.nesting == MAX_EXPRESSION_DEPTH {
            self.limit = Some(ExpressionLimit::Depth);
            return None;
        }
        self.nesting += 1;
        let result = parse(self);
        self.nesting -= 1;
        result
    }

    // Bound allocation even for malformed inputs that never yield a complete tree.
    fn count_node(&mut self) -> Option<()> {
        self.nodes += 1;
        if self.nodes > MAX_EXPRESSION_NODES {
            self.limit = Some(ExpressionLimit::Size);
            return None;
        }
        Some(())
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
                    self.count_node()?;
                    left = Expr::Add(Box::new(left), Box::new(right));
                }
                Some('-') => {
                    self.advance();
                    let right = self.parse_multiplicative()?;
                    self.count_node()?;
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
                    self.count_node()?;
                    left = Expr::Mul(Box::new(left), Box::new(right));
                }
                Some('/') => {
                    self.advance();
                    let right = self.parse_power()?;
                    self.count_node()?;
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
            self.count_node()?;
            let right = self.nested(Self::parse_power)?;
            return Some(Expr::Pow(Box::new(left), Box::new(right)));
        }

        Some(left)
    }

    fn parse_unary(&mut self) -> Option<Expr> {
        self.skip_whitespace();
        if self.peek() == Some('-') {
            self.advance();
            self.count_node()?;
            let expr = self.nested(Self::parse_unary)?;
            return Some(Expr::Neg(Box::new(expr)));
        }
        if self.peek() == Some('+') {
            self.advance();
            return self.nested(Self::parse_unary);
        }
        self.parse_primary()
    }

    fn parse_primary(&mut self) -> Option<Expr> {
        self.skip_whitespace();

        match self.peek() {
            Some('(') => {
                self.advance();
                let expr = self.nested(Self::parse_additive)?;
                self.skip_whitespace();
                if self.peek() == Some(')') {
                    self.advance();
                } else if self.behavioral {
                    return None;
                }
                Some(expr)
            }
            Some('{') => {
                self.advance();
                let expr = self.nested(Self::parse_additive)?;
                self.skip_whitespace();
                if self.peek() == Some('}') {
                    self.advance();
                } else if self.behavioral {
                    return None;
                }
                Some(expr)
            }
            Some(c) if c.is_ascii_digit() => self.parse_number(),
            Some('.') if self.behavioral => self.parse_number(),
            Some(c) if c.is_alphabetic() || c == '_' || c == '\'' || c == '[' || c == ']' => {
                self.parse_identifier_or_func()
            }
            _ => None,
        }
    }

    fn parse_number(&mut self) -> Option<Expr> {
        self.count_node()?;
        let start = self.pos;
        let mut has_dot = false;
        let mut has_exp = false;

        while let Some(c) = self.peek() {
            if c.is_ascii_digit() {
                self.advance();
            } else if c == '.' && !has_dot {
                has_dot = true;
                self.advance();
            } else if (c == 'e' || c == 'E') && !has_exp {
                has_exp = true;
                self.advance();
                if matches!(self.peek(), Some('+' | '-')) {
                    self.advance();
                }
            } else {
                break;
            }
        }

        let number = self.input[start..self.pos]
            .iter()
            .collect::<String>()
            .parse::<f64>()
            .ok()?;
        let scale = if self.behavioral {
            self.parse_spice_scale()
        } else if let Some(
            suffix @ ('k' | 'K' | 'm' | 'u' | 'U' | 'n' | 'N' | 'p' | 'P' | 'f' | 'F' | 'g' | 'G'),
        ) = self.peek()
        {
            self.advance();
            spice_scale(std::iter::once(suffix)).0
        } else {
            1.0
        };
        Some(Expr::Number(number * scale))
    }

    fn parse_spice_scale(&mut self) -> f64 {
        let start = self.pos;
        while self
            .peek()
            .is_some_and(|character| character.is_ascii_alphabetic())
        {
            self.advance();
        }
        spice_scale(self.input[start..self.pos].iter().copied()).0
    }

    fn parse_identifier_or_func(&mut self) -> Option<Expr> {
        self.count_node()?;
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
            if self.behavioral {
                match name.to_ascii_uppercase().as_str() {
                    "V" => return self.parse_voltage_reference(),
                    "I" => return self.parse_current_reference(),
                    _ => {}
                }
            }
            let arg1 = self.nested(Self::parse_additive)?;
            self.skip_whitespace();
            if self.peek() == Some(')') {
                self.advance();
                return Some(Expr::Func(name.to_uppercase(), Box::new(arg1)));
            }
            if self.peek() == Some(',') {
                self.advance();
                let arg2 = self.nested(Self::parse_additive)?;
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
                    let arg3 = self.nested(Self::parse_additive)?;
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
            return (!self.behavioral).then(|| Expr::Func(name.to_uppercase(), Box::new(arg1)));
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

    fn parse_voltage_reference(&mut self) -> Option<Expr> {
        let positive = Expr::VoltageAt(self.parse_reference_name()?);
        let expression = if self.peek() == Some(',') {
            self.advance();
            // V(a,b) expands to two references and a subtraction.
            self.count_node()?;
            self.count_node()?;
            let negative = Expr::VoltageAt(self.parse_reference_name()?);
            Expr::Sub(Box::new(positive), Box::new(negative))
        } else {
            positive
        };
        (self.advance() == Some(')')).then_some(expression)
    }

    fn parse_current_reference(&mut self) -> Option<Expr> {
        let name = self.parse_reference_name()?;
        (self.advance() == Some(')')).then_some(Expr::CurrentAt(name))
    }

    fn parse_reference_name(&mut self) -> Option<String> {
        self.skip_whitespace();
        let start = self.pos;
        while self.peek().is_some_and(|character| {
            character.is_alphanumeric()
                || matches!(character, '_' | '\'' | '[' | ']' | '$' | '.' | ':' | '#')
        }) {
            self.advance();
        }
        let name = self.input[start..self.pos].iter().collect::<String>();
        self.skip_whitespace();
        (!name.is_empty()).then_some(name)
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
    parse_behavioral_checked(s).ok().flatten()
}

pub(crate) fn parse_behavioral_checked(s: &str) -> Result<Option<Expr>, ExpressionLimit> {
    let mut parser = ExpressionParser::new(s);
    parser.behavioral = true;
    let expression = parser.parse();
    if let Some(limit) = parser.limit {
        return Err(limit);
    }
    parser.skip_whitespace();
    Ok(expression.filter(|_| parser.peek().is_none()))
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
        let ctx = EvalContext {
            params: params.clone(),
            ..EvalContext::default()
        };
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

    #[test]
    fn behavioral_references_preserve_names_and_type() {
        assert!(matches!(
            parse_behavioral_expr("v(08)"),
            Some(Expr::VoltageAt(ref name)) if name == "08"
        ));
        assert!(matches!(
            parse_behavioral_expr("I(Xload.Vsense)"),
            Some(Expr::CurrentAt(ref name)) if name == "Xload.Vsense"
        ));
        assert!(matches!(
            parse_behavioral_expr("V( 0 )"),
            Some(Expr::VoltageAt(ref name)) if name == "0"
        ));
    }

    #[test]
    fn behavioral_binding_visits_nested_expressions_without_renaming_parameters() {
        let mut expression =
            parse_behavioral_expr("{ IF(1, -ABS(MIN(V(p, n), 2*I(Vsense))), V(0)) + GAIN }")
                .unwrap();
        let mut node_names = Vec::new();
        let mut branch_names = Vec::new();
        expression.bind_circuit_references(
            &mut |name| {
                node_names.push(name.to_string());
                match name {
                    "p" => "top_input".into(),
                    "0" => "0".into(),
                    name => format!("Xload.{name}"),
                }
            },
            &mut |name| {
                branch_names.push(name.to_string());
                format!("Xload.{name}")
            },
        );
        let ctx = EvalContext::new()
            .with_node_voltage("top_input", 5.0)
            .with_node_voltage("Xload.n", 2.0)
            .with_node_voltage("0", 0.0)
            .with_branch_current("Xload.Vsense", 2.0)
            .with_param("GAIN", 7.0);

        assert_eq!(node_names, ["p", "n", "0"]);
        assert_eq!(branch_names, ["Vsense"]);
        assert_eq!(expression.evaluate(&ctx), Some(4.0));
    }

    #[test]
    fn behavioral_expression_rejects_incomplete_or_trailing_input() {
        for invalid in [
            "1 junk",
            "{2",
            "2}",
            "(3",
            "ABS(1",
            "MIN(1, 2",
            "IF(1, 2, 3",
            "V( a b )",
            "V(a,)",
            "V(a,b,c)",
            "I(a,b)",
            "V()",
        ] {
            assert!(parse_behavioral_expr(invalid).is_none(), "{invalid}");
        }
        assert_eq!(parse_parameter_value("1 junk"), Some(1.0));
    }

    #[test]
    fn behavioral_numbers_allow_spice_scale_and_unit_suffixes() {
        let ctx = EvalContext::new();
        for (text, expected) in [(".5V", 0.5), ("22MegHz", 22e6), ("3mA", 3e-3)] {
            let value = parse_behavioral_expr(text).unwrap().evaluate(&ctx).unwrap();
            assert_eq!(value, expected, "{text}");
        }
    }
}
