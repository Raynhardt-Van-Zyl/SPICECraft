pub(crate) mod affine;
mod limits;
pub(crate) mod table;
pub(crate) mod tangent;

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
        } else if affine::is_nonlinear(self, params) {
            if let Some((_, reason)) = tangent::refused_function(self) {
                return Err(reason);
            }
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
        if let Some(name) = self.source_function() {
            return Err(format!(
                "function '{name}' is only available in behavioral sources"
            ));
        }
        if self.requires_runtime_values(ctx)? {
            return Err("constant expression cannot use time or circuit references".into());
        }
        self.evaluate_bounded(ctx)
            .filter(|v| v.is_finite())
            .ok_or_else(|| "constant expression has no finite value".into())
    }

    /// Whether the value depends on a condition, a sign, bounds or a table.
    pub(crate) fn has_condition(&self) -> bool {
        match self {
            Expr::Func3(..) => true,
            Expr::Func(name, _) if name == "SGN" || name == "!" => true,
            Expr::Func2(name, ..) if is_operator(name) || table::is_table(name) => true,
            _ => self.children().any(Self::has_condition),
        }
    }

    /// Find a function that ngspice 44.2 does not have in parameters or reads
    /// differently there.
    fn source_function(&self) -> Option<&str> {
        match self {
            Expr::Func(name, _) if name == "SGN" => Some(name),
            Expr::Func3(name, ..) if name == "LIMIT" => Some(name),
            Expr::Func(name, _) | Expr::Func2(name, ..) if table::is_table(name) => Some(name),
            _ => self.children().find_map(Self::source_function),
        }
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
                    | "ATAN" | "SINH" | "COSH" | "TANH" | "PI" | "TIME" | "SGN" | "!" => {}
                    name if table::is_table(name) => return Err(table::TOO_FEW.into()),
                    _ => return Err(format!("unsupported function '{name}' with one argument")),
                }
                Self::validate_terms([arg], ctx, name == "TIME")
            }
            Expr::Func2(name, input, points) if table::is_table(name) => {
                table::Table::read(name, points, ctx)?;
                input.requires_runtime_values(ctx)
            }
            Expr::Func2(name, first, second) => match name.as_str() {
                "MIN" | "MAX" | "ATAN2" | "PWR" | "PWRS" => {
                    Self::validate_terms([first, second], ctx, false)
                }
                name if is_operator(name) => Self::validate_terms([first, second], ctx, false),
                _ => Err(format!("unsupported function '{name}' with two arguments")),
            },
            Expr::Func3(name, first, second, third) => match name.as_str() {
                "IF" | "LIMIT" => Self::validate_terms([first, second, third], ctx, false),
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
                if b_val == 0.0 || !b_val.is_finite() {
                    return None;
                }
                let quotient = a_val / b_val;
                quotient.is_finite().then_some(quotient)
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
                    "SGN" => Some(sign(arg_val)),
                    "!" => (!arg_val.is_nan()).then(|| f64::from(arg_val == 0.0)),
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
            Expr::Func2(name, input, points) if table::is_table(name) => {
                let table = table::Table::read(name, points, ctx).ok()?;
                Some(table.at(input.evaluate_bounded(ctx)?).0)
            }
            Expr::Func2(name, arg1, arg2) => {
                let arg1_val = arg1.evaluate_bounded(ctx)?;
                let arg2_val = arg2.evaluate_bounded(ctx)?;
                match name.to_uppercase().as_str() {
                    "MIN" => Some(arg1_val.min(arg2_val)),
                    "MAX" => Some(arg1_val.max(arg2_val)),
                    "ATAN2" => Some(arg1_val.atan2(arg2_val)),
                    "PWR" => Some(arg1_val.powf(arg2_val)),
                    "PWRS" => Some(arg1_val.abs().powf(arg2_val) * arg1_val.signum()),
                    operator => operate(operator, arg1_val, arg2_val),
                }
            }
            Expr::Func3(name, arg1, arg2, arg3) => {
                let arg1_val = arg1.evaluate_bounded(ctx)?;
                match name.to_uppercase().as_str() {
                    // The other branch may have no value here, as in
                    // `time > 0 ? sin(time)/time : 1` at zero.
                    "IF" if arg1_val != 0.0 => arg2.evaluate_bounded(ctx),
                    "IF" => arg3.evaluate_bounded(ctx),
                    "LIMIT" => {
                        let first = arg2.evaluate_bounded(ctx)?;
                        let second = arg3.evaluate_bounded(ctx)?;
                        limit(arg1_val, first, second)
                    }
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

/// Sign as in ngspice, where `sgn(0)` is zero.
fn sign(value: f64) -> f64 {
    if value == 0.0 {
        0.0
    } else {
        value.signum()
    }
}

/// Clamp a value between two bounds in either order.
fn limit(value: f64, first: f64, second: f64) -> Option<f64> {
    let bounded = value.max(first.min(second)).min(first.max(second));
    (!(value.is_nan() || first.is_nan() || second.is_nan())).then_some(bounded)
}

/// Comparisons and logic are stored as functions with these names.
fn is_operator(name: &str) -> bool {
    matches!(name, ">" | "<" | ">=" | "<=" | "==" | "!=" | "&&" | "||")
}

/// The result is one or zero. Any value but zero counts as true.
fn operate(operator: &str, left: f64, right: f64) -> Option<f64> {
    if left.is_nan() || right.is_nan() {
        return None;
    }
    let holds = match operator {
        ">" => left > right,
        "<" => left < right,
        ">=" => left >= right,
        "<=" => left <= right,
        "==" => left == right,
        "!=" => left != right,
        "&&" => left != 0.0 && right != 0.0,
        "||" => left != 0.0 || right != 0.0,
        _ => return None,
    };
    Some(f64::from(holds))
}

pub struct ExpressionParser {
    pos: usize,
    input: Vec<char>,
    behavioral: bool,
    /// A sign after an operator binds before `^`, as in ngspice parameters.
    sign_first: bool,
    /// Accept comparisons, logic and `?:`. Only behavioral sources have them.
    logic: bool,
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
            sign_first: true,
            logic: false,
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
        let expression = self.parse_expression()?;
        // Iterative left-associative parsing can create deep trees without
        // increasing the recursive syntax depth.
        if let Err(limit) = expression.check_limits() {
            self.limit = Some(limit);
            return None;
        }
        Some(expression)
    }

    fn nested(&mut self, parse: impl FnOnce(&mut Self) -> Option<Expr>) -> Option<Expr> {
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

    fn parse_expression(&mut self) -> Option<Expr> {
        if !self.logic {
            return self.parse_additive();
        }
        let condition = self.parse_either()?;
        if !self.accept("?") {
            return Some(condition);
        }
        self.count_node()?;
        let holds = self.nested(Self::parse_expression)?;
        if !self.accept(":") {
            return None;
        }
        let otherwise = self.nested(Self::parse_expression)?;
        Some(Expr::Func3(
            "IF".into(),
            Box::new(condition),
            Box::new(holds),
            Box::new(otherwise),
        ))
    }

    /// Skip this symbol if it comes next.
    fn accept(&mut self, symbol: &str) -> bool {
        self.skip_whitespace();
        let length = symbol.chars().count();
        let next = self.input.get(self.pos..self.pos + length);
        let found = next.is_some_and(|next| next.iter().copied().eq(symbol.chars()));
        if found {
            self.pos += length;
        }
        found
    }

    fn join(&mut self, operator: &str, left: Expr, right: Expr) -> Option<Expr> {
        self.count_node()?;
        Some(Expr::Func2(
            operator.into(),
            Box::new(left),
            Box::new(right),
        ))
    }

    fn parse_either(&mut self) -> Option<Expr> {
        let mut left = self.parse_both()?;
        while self.accept("||") {
            let right = self.parse_both()?;
            left = self.join("||", left, right)?;
        }
        Some(left)
    }

    fn parse_both(&mut self) -> Option<Expr> {
        let mut left = self.parse_comparison()?;
        while self.accept("&&") {
            let right = self.parse_comparison()?;
            left = self.join("&&", left, right)?;
        }
        Some(left)
    }

    /// A chain such as `a > b > c` compares a result of one or zero, which is
    /// hardly ever meant. The parser stops at the second operator.
    fn parse_comparison(&mut self) -> Option<Expr> {
        const OPERATORS: [(&str, &str); 7] = [
            (">=", ">="),
            ("<=", "<="),
            ("<>", "!="),
            ("==", "=="),
            ("!=", "!="),
            (">", ">"),
            ("<", "<"),
        ];
        let left = self.parse_additive()?;
        let operator = OPERATORS.iter().find(|(symbol, _)| self.accept(symbol));
        let Some((_, name)) = operator else {
            return Some(left);
        };
        let right = self.parse_additive()?;
        self.join(name, left, right)
    }

    fn parse_additive(&mut self) -> Option<Expr> {
        let mut left = self.parse_multiplicative(true)?;

        loop {
            self.skip_whitespace();
            match self.peek() {
                Some('+') => {
                    self.advance();
                    let right = self.parse_multiplicative(false)?;
                    self.count_node()?;
                    left = Expr::Add(Box::new(left), Box::new(right));
                }
                Some('-') => {
                    self.advance();
                    let right = self.parse_multiplicative(false)?;
                    self.count_node()?;
                    left = Expr::Sub(Box::new(left), Box::new(right));
                }
                _ => break,
            }
        }

        Some(left)
    }

    /// `leading` marks the first term of an expression or of a bracket.
    fn parse_multiplicative(&mut self, leading: bool) -> Option<Expr> {
        let mut left = self.parse_power(leading)?;

        loop {
            self.skip_whitespace();
            match self.peek() {
                Some('*') => {
                    self.advance();
                    let right = self.parse_power(false)?;
                    self.count_node()?;
                    left = Expr::Mul(Box::new(left), Box::new(right));
                }
                Some('/') => {
                    self.advance();
                    let right = self.parse_power(false)?;
                    self.count_node()?;
                    left = Expr::Div(Box::new(left), Box::new(right));
                }
                _ => break,
            }
        }

        Some(left)
    }

    /// `-x^2` is `-(x^2)`. After an operator, as in `2*-3^2`, ngspice agrees in
    /// a behavioral source but reads `(-3)^2` in a parameter expression.
    fn parse_power(&mut self, leading: bool) -> Option<Expr> {
        self.skip_whitespace();
        if leading || !self.sign_first {
            match self.peek() {
                Some('-') => {
                    self.advance();
                    self.count_node()?;
                    let operand = self.nested(|parser| parser.parse_power(leading))?;
                    return Some(Expr::Neg(Box::new(operand)));
                }
                Some('+') => {
                    self.advance();
                    return self.nested(|parser| parser.parse_power(leading));
                }
                Some('!') if self.logic => {
                    self.advance();
                    self.count_node()?;
                    let operand = self.nested(|parser| parser.parse_power(leading))?;
                    return Some(Expr::Func("!".into(), Box::new(operand)));
                }
                _ => {}
            }
        }
        let left = self.parse_unary()?;

        self.skip_whitespace();
        if self.peek() == Some('^') {
            self.advance();
            self.count_node()?;
            let right = self.nested(|parser| parser.parse_power(false))?;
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
                let expr = self.nested(Self::parse_expression)?;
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
                let expr = self.nested(Self::parse_expression)?;
                self.skip_whitespace();
                if self.peek() == Some('}') {
                    self.advance();
                } else if self.behavioral {
                    return None;
                }
                Some(expr)
            }
            Some(c) if c.is_ascii_digit() || c == '.' => self.parse_number(),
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

        while self.peek().is_some_and(|c| c.is_ascii_alphabetic()) {
            self.advance();
        }
        let token: String = self.input[start..self.pos].iter().collect();
        // Preserve overflow for the validator's diagnostic, but never let a
        // nonzero literal underflow to a valid zero in a checked expression.
        let value = crate::decimal::legacy_value(&token)?;
        if self.behavioral && value == 0.0 && crate::decimal::literal_value(&token).is_none() {
            return None;
        }
        Some(Expr::Number(value))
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
                    name if table::is_table(name) => return self.parse_table(name),
                    _ => {}
                }
            }
            let arg1 = self.nested(Self::parse_expression)?;
            self.skip_whitespace();
            if self.peek() == Some(')') {
                self.advance();
                return Some(Expr::Func(name.to_uppercase(), Box::new(arg1)));
            }
            if self.peek() == Some(',') {
                self.advance();
                let arg2 = self.nested(Self::parse_expression)?;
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
                    let arg3 = self.nested(Self::parse_expression)?;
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

    /// Read the input and any number of values.
    fn parse_table(&mut self, name: &str) -> Option<Expr> {
        let input = self.nested(Self::parse_expression)?;
        let mut values = Vec::new();
        while self.accept(",") {
            // One node joins this value to the others.
            self.count_node()?;
            values.push(self.nested(Self::parse_expression)?);
        }
        self.accept(")").then(|| table::call(name, input, values))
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
        (first.is_alphabetic() || first == '_')
            && name.chars().all(|c| c.is_alphanumeric() || c == '_')
    }
}

pub fn parse_behavioral_expr(s: &str) -> Option<Expr> {
    parse_behavioral_checked(s).ok().flatten()
}

pub(crate) fn parse_behavioral_checked(s: &str) -> Result<Option<Expr>, ExpressionLimit> {
    parse_checked(s, false)
}

/// Read a complete expression of numbers and parameters.
pub(crate) fn parse_constant_checked(s: &str) -> Result<Option<Expr>, ExpressionLimit> {
    parse_checked(s, true)
}

fn parse_checked(s: &str, sign_first: bool) -> Result<Option<Expr>, ExpressionLimit> {
    let mut parser = ExpressionParser::new(s);
    parser.behavioral = true;
    parser.sign_first = sign_first;
    parser.logic = !sign_first;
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

/// Find a part that ngspice 44.2 reads in another way, and whether a power or
/// a sign is unclear. This is a chain such as `2^3^2`. With `sign_first` it is
/// also a minus between an operator and the base of a power, as in `2*-3^2`.
/// A minus between an operator and anything but a number counts too, as in
/// `2*-x`, and so does a second sign, as in `--x`. Depending on what follows,
/// ngspice refuses these, negates too much or gives the same value.
pub(crate) fn unclear_order(text: &str, sign_first: bool) -> Option<(&'static str, &str)> {
    let mut levels = vec![Level::default()];
    let mut index = 0;
    while let Some(c) = text[index..].chars().next() {
        let level = levels.last_mut()?;
        let end = index + c.len_utf8();
        match c {
            '^' => {
                let start = level.operand.take().unwrap_or(index);
                let first = match level.before {
                    Before::Power(first) => Some(first),
                    before if sign_first && level.minus => {
                        // One sign before an expression applies to its result.
                        (level.signs > 1 || !matches!(before, Before::Nothing))
                            .then_some(level.sign_start)
                    }
                    _ => None,
                };
                if let Some(first) = first {
                    return Some(("power", &text[first..exponent_end(text, end)]));
                }
                *level = Level::after(Before::Power(start));
            }
            '+' | '-' if level.operand.is_some() => *level = Level::after(Before::Operator),
            '+' | '-' => {
                if level.signs == 0 {
                    level.sign_start = index;
                }
                level.signs += 1;
                level.minus |= c == '-';
                let operand = text[end..].trim_start();
                let is_name = operand.starts_with(|c: char| {
                    matches!(c, '(' | '{') || in_word(c) && !c.is_ascii_digit() && c != '.'
                });
                let is_unclear =
                    level.signs > 1 || is_name && !matches!(level.before, Before::Nothing);
                if sign_first && level.minus && is_unclear && !level.in_power {
                    // The end is the same for every sign before this operand.
                    let stop = exponent_end(text, end);
                    // The power decides below.
                    level.in_power = text[stop..].trim_start().starts_with('^');
                    if !level.in_power {
                        return Some(("sign", &text[level.sign_start..stop]));
                    }
                }
            }
            '*' | '/' => *level = Level::after(Before::Operator),
            '(' | '{' => {
                // A name just before the bracket belongs to the call.
                level.group = level.operand.unwrap_or(index);
                levels.push(Level::default());
                if levels.len() > MAX_EXPRESSION_DEPTH + 1 {
                    // The parser refuses it. Do not search every level again.
                    return None;
                }
            }
            ')' | '}' => {
                levels.pop();
                match levels.last_mut() {
                    Some(level) => level.operand = Some(level.group),
                    None => levels.push(Level::default()),
                }
            }
            _ if c.is_whitespace() => {}
            _ if in_word(c) => {
                // A second word without an operator starts another field.
                if level.operand.is_some() {
                    *level = Level::default();
                }
                level.operand = Some(index);
                index = word_end(text, index);
                continue;
            }
            _ => *level = Level::default(),
        }
        index = end;
    }
    None
}

#[derive(Clone, Copy, Default)]
enum Before {
    #[default]
    Nothing,
    Operator,
    /// The first base of the chain starts here.
    Power(usize),
}

/// What precedes the next operand between two brackets.
#[derive(Default)]
struct Level {
    before: Before,
    signs: usize,
    minus: bool,
    sign_start: usize,
    /// A `^` follows the operand after these signs.
    in_power: bool,
    operand: Option<usize>,
    group: usize,
}

impl Level {
    fn after(before: Before) -> Self {
        Self {
            before,
            ..Self::default()
        }
    }
}

fn in_word(c: char) -> bool {
    c.is_alphanumeric() || "_.$[]#".contains(c)
}

/// End of a name or number. The sign in `1e-3` belongs to the number.
fn word_end(text: &str, start: usize) -> usize {
    let rest = &text[start..];
    let end = |from: usize| {
        let length = rest[from..].find(|c| !in_word(c));
        length.map_or(rest.len(), |length| from + length)
    };
    let word = end(0);
    let mantissa = rest[..word].strip_suffix(['e', 'E']);
    let exponent = mantissa.is_some_and(|mantissa| {
        mantissa.contains(|c: char| c.is_ascii_digit())
            && mantissa.chars().all(|c| c.is_ascii_digit() || c == '.')
    }) && rest[word..].starts_with(['+', '-']);
    start + if exponent { end(word + 1) } else { word }
}

/// End of the operand after `^`, to quote it in a message.
fn exponent_end(text: &str, start: usize) -> usize {
    let skip = |from: usize, signs: bool| {
        let rest = text[from..]
            .trim_start_matches(|c: char| c.is_whitespace() || signs && matches!(c, '+' | '-'));
        text.len() - rest.len()
    };
    let end = word_end(text, skip(start, true));
    let open = skip(end, false);
    if !text[open..].starts_with(['(', '{']) {
        return end;
    }
    let mut depth = 0;
    for (index, c) in text[open..].char_indices() {
        match c {
            '(' | '{' => depth += 1,
            ')' | '}' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return open + index + 1;
        }
    }
    text.len()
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
    fn leading_underscore_identifies_a_scalar_without_shadowing_explicit_probes() {
        let context = EvalContext::new()
            .with_param("_gain", 3.0)
            .with_node_voltage("_gain", 5.0);
        let gain = parse_behavioral_expr("_GAIN").unwrap();
        assert_eq!(gain.evaluate_constant(&context), Ok(3.0));
        let difference = parse_behavioral_expr("V(_gain) - _gain").unwrap();
        assert_eq!(difference.evaluate(&context), Some(2.0));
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
