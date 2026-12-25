//! Values and exact slopes of nonlinear behavioral expressions.
//!
//! Every rule returns the derivative together with the value, so no
//! difference quotient is involved. The functions mean the same as in the B
//! sources of ngspice 44.2, or they are refused by name.
use super::{
    affine::{
        collect_references, is_reference_function, legacy_reference, named_values, reference_error,
        uses_circuit_references, CircuitReference,
    },
    limit, operate, sign,
    table::{is_table, Table},
    EvalContext, Expr,
};
use std::collections::{BTreeSet, HashMap};

#[derive(Clone, Debug, thiserror::Error)]
pub(crate) enum Fault {
    /// Outside the domain or the number range at these circuit quantities.
    /// A Newton trial can come back from there.
    #[error("{0}")]
    Domain(String),
    /// No circuit quantity can make this expression valid.
    #[error("{0}")]
    Invalid(String),
}

type Result<T> = std::result::Result<T, Fault>;

/// An expression at one set of circuit quantities.
#[derive(Debug)]
pub(crate) struct Tangent {
    pub(crate) value: f64,
    /// Slopes in the order of [`Nonlinear::references`]. They can be infinite,
    /// as for `sqrt(0)`.
    pub(crate) slopes: Vec<f64>,
    /// Arguments of the exponentials, to limit a Newton step.
    pub(crate) exponents: Vec<f64>,
    /// The outcome of every condition that was evaluated.
    pub(crate) conditions: Vec<bool>,
}

pub(crate) struct Nonlinear<'a> {
    expression: &'a Expr,
    context: EvalContext,
    pub(crate) references: Vec<CircuitReference<'a>>,
}

impl<'a> Nonlinear<'a> {
    pub(crate) fn new(expression: &'a Expr, params: &HashMap<String, f64>, time: f64) -> Self {
        let mut references = BTreeSet::new();
        collect_references(expression, &mut references);
        Self {
            expression,
            context: named_values(expression, params, time),
            references: references.into_iter().collect(),
        }
    }

    pub(crate) fn set_time(&mut self, time: f64) {
        self.context.time = time;
    }

    /// Evaluate at one value per reference.
    pub(crate) fn at(&self, inputs: &[f64]) -> Result<Tangent> {
        let mut trial = Trial {
            source: self,
            inputs,
            exponents: Vec::new(),
            conditions: Vec::new(),
        };
        let mut result = trial.evaluate(self.expression)?;
        result.slopes.resize(self.references.len(), 0.0);
        Ok(Tangent {
            value: result.value,
            slopes: result.slopes,
            exponents: trial.exponents,
            conditions: trial.conditions,
        })
    }
}

/// Find a function of a circuit quantity that ngspice 44.2 does not have or
/// reads in more than one way. Return its name and what to do.
pub(crate) fn refused_function(expression: &Expr) -> Option<(&str, String)> {
    if let Expr::Func(name, _) | Expr::Func2(name, ..) = expression {
        if !is_reference_function(name) && uses_circuit_references(expression) {
            if let Some(reason) = refusal(name) {
                return Some((name, reason));
            }
        }
    }
    expression.children().find_map(refused_function)
}

fn refusal(name: &str) -> Option<String> {
    let reason = match name {
        "PWR" | "PWRS" => {
            "has more than one meaning in ngspice 44.2. Write abs(x)^y, or sgn(x)*abs(x)^y"
        }
        "ATAN2" | "PI" | "TIME" => "does not exist in ngspice 44.2",
        _ => return None,
    };
    Some(format!("function '{name}' of a circuit quantity {reason}"))
}

/// A value with one slope per reference, or none for a part of the
/// expression without circuit quantities.
struct Dual {
    value: f64,
    slopes: Vec<f64>,
}

impl Dual {
    fn constant(value: f64) -> Self {
        Self {
            value,
            slopes: Vec::new(),
        }
    }

    fn is_constant(&self) -> bool {
        self.slopes.is_empty()
    }

    /// Apply the chain rule.
    fn chain(mut self, value: f64, slope: f64) -> Self {
        self.value = value;
        for inner in &mut self.slopes {
            *inner = scaled(slope, *inner);
        }
        self
    }

    /// Combine two operands with the partial derivatives by each.
    fn combine(self, other: Self, value: f64, by_self: f64, by_other: f64) -> Self {
        let count = self.slopes.len().max(other.slopes.len());
        let slope = |operand: &Self, i: usize| operand.slopes.get(i).copied().unwrap_or(0.0);
        Self {
            value,
            slopes: (0..count)
                .map(|i| scaled(by_self, slope(&self, i)) + scaled(by_other, slope(&other, i)))
                .collect(),
        }
    }
}

/// A constant operand has no slope, even below an infinite one.
fn scaled(outer: f64, inner: f64) -> f64 {
    if outer == 0.0 || inner == 0.0 {
        0.0
    } else {
        outer * inner
    }
}

struct Trial<'a, 'b> {
    source: &'b Nonlinear<'a>,
    inputs: &'b [f64],
    exponents: Vec<f64>,
    conditions: Vec<bool>,
}

impl Trial<'_, '_> {
    fn evaluate(&mut self, expression: &Expr) -> Result<Dual> {
        let result = match expression {
            Expr::Number(value) => Dual::constant(*value),
            Expr::Parameter(name) | Expr::Var(name) => {
                let value = expression.evaluate_bounded(&self.source.context);
                Dual::constant(value.ok_or_else(|| {
                    Fault::Invalid(format!("unknown parameter or variable '{name}'"))
                })?)
            }
            Expr::VoltageAt(name) => self.reference(CircuitReference::Voltage(name)),
            Expr::CurrentAt(name) => self.reference(CircuitReference::Current(name)),
            Expr::Func(name, target) if is_reference_function(name) => match target.as_ref() {
                Expr::Parameter(target) | Expr::Var(target) => {
                    self.reference(legacy_reference(name, target))
                }
                _ => return Err(Fault::Invalid(reference_error(name))),
            },
            Expr::Neg(operand) => {
                let operand = self.evaluate(operand)?;
                let value = -operand.value;
                operand.chain(value, -1.0)
            }
            Expr::Add(left, right) => {
                let (a, b) = (self.evaluate(left)?, self.evaluate(right)?);
                let value = a.value + b.value;
                a.combine(b, value, 1.0, 1.0)
            }
            Expr::Sub(left, right) => {
                let (a, b) = (self.evaluate(left)?, self.evaluate(right)?);
                let value = a.value - b.value;
                a.combine(b, value, 1.0, -1.0)
            }
            Expr::Mul(left, right) => {
                let (a, b) = (self.evaluate(left)?, self.evaluate(right)?);
                let (x, y) = (a.value, b.value);
                a.combine(b, x * y, y, x)
            }
            Expr::Div(left, right) => {
                let (a, b) = (self.evaluate(left)?, self.evaluate(right)?);
                let (x, y) = (a.value, b.value);
                if y == 0.0 {
                    return Err(Fault::Domain("division by zero".into()));
                }
                let quotient = x / y;
                a.combine(b, quotient, y.recip(), -quotient / y)
            }
            Expr::Pow(base, exponent) => {
                let (a, b) = (self.evaluate(base)?, self.evaluate(exponent)?);
                power(a, b)?
            }
            Expr::Func(name, argument) => {
                let argument = self.evaluate(argument)?;
                self.function(&name.to_ascii_uppercase(), argument)?
            }
            Expr::Func2(name, input, points) if is_table(name) => {
                let input = self.evaluate(input)?;
                let table =
                    Table::read(name, points, &self.source.context).map_err(Fault::Invalid)?;
                self.conditions.extend(table.jumps(input.value));
                let (value, slope) = table.at(input.value);
                input.chain(value, slope)
            }
            Expr::Func2(name, left, right) => {
                let (a, b) = (self.evaluate(left)?, self.evaluate(right)?);
                self.function_of_two(&name.to_ascii_uppercase(), a, b)?
            }
            Expr::Func3(name, condition, holds, otherwise) if name.eq_ignore_ascii_case("IF") => {
                let condition = self.evaluate(condition)?;
                let holds_now = condition.value != 0.0;
                if !condition.is_constant() {
                    self.conditions.push(holds_now);
                }
                // The other branch may be undefined here, as in
                // `V(a) > 0 ? ln(V(a)) : 0`.
                self.evaluate(if holds_now { holds } else { otherwise })?
            }
            Expr::Func3(name, value, first, second) if name.eq_ignore_ascii_case("LIMIT") => {
                let value = self.evaluate(value)?;
                let (first, second) = (self.evaluate(first)?, self.evaluate(second)?);
                let bounded = limit(value.value, first.value, second.value)
                    .ok_or_else(|| undefined(name, value.value))?;
                if bounded == value.value {
                    value
                } else if bounded == first.value {
                    first
                } else {
                    second
                }
            }
            Expr::Func3(name, ..) => {
                return Err(Fault::Invalid(format!("unsupported function '{name}'")))
            }
        };
        if result.value.is_finite() {
            Ok(result)
        } else {
            Err(Fault::Domain(match expression {
                Expr::Func(name, _) | Expr::Func2(name, ..) | Expr::Func3(name, ..) => {
                    format!("the value of function '{name}' is too large")
                }
                _ => "a value in the expression is too large".into(),
            }))
        }
    }

    fn reference(&self, reference: CircuitReference<'_>) -> Dual {
        let references = &self.source.references;
        let mut slopes = vec![0.0; references.len()];
        let index = references.binary_search(&reference).ok();
        let value = index.and_then(|index| {
            slopes[index] = 1.0;
            self.inputs.get(index).copied()
        });
        Dual {
            value: value.unwrap_or(0.0),
            slopes,
        }
    }

    fn function(&mut self, name: &str, argument: Dual) -> Result<Dual> {
        let x = argument.value;
        // Time can also carry a sign through zero.
        if matches!(name, "SGN" | "!") {
            self.conditions.push(x > 0.0);
            self.conditions.push(x < 0.0);
        }
        if argument.is_constant() {
            let call = Expr::Func(name.into(), Box::new(Expr::Number(x)));
            return self.scalar(name, x, &call);
        }
        let steep = 1.0 / x;
        let (value, slope) = match name {
            "SIN" => (x.sin(), x.cos()),
            "COS" => (x.cos(), -x.sin()),
            "TAN" => (x.tan(), x.tan().mul_add(x.tan(), 1.0)),
            "ATAN" => (x.atan(), x.mul_add(x, 1.0).recip()),
            "TANH" => (x.tanh(), x.cosh().recip().powi(2)),
            "EXP" => {
                self.exponents.push(x);
                (x.exp(), x.exp())
            }
            "SINH" => {
                self.exponents.push(x.abs());
                (x.sinh(), x.cosh())
            }
            "COSH" => {
                self.exponents.push(x.abs());
                (x.cosh(), x.sinh())
            }
            "LN" | "LOG" if x > 0.0 => (x.ln(), steep),
            "LOG10" if x > 0.0 => (x.log10(), steep / std::f64::consts::LN_10),
            "SQRT" if x >= 0.0 => (x.sqrt(), 0.5 / x.sqrt()),
            "ABS" => (x.abs(), sign(x)),
            "SGN" => (sign(x), 0.0),
            "!" => (f64::from(x == 0.0), 0.0),
            "LN" | "LOG" | "LOG10" | "SQRT" => return Err(undefined(name, x)),
            _ => return Err(unsupported(name)),
        };
        Ok(argument.chain(value, slope))
    }

    fn function_of_two(&mut self, name: &str, left: Dual, right: Dual) -> Result<Dual> {
        let (a, b) = (left.value, right.value);
        let constant = left.is_constant() && right.is_constant();
        if let Some(value) = operate(name, a, b) {
            self.conditions.push(value != 0.0);
            return Ok(left.combine(right, value, 0.0, 0.0));
        }
        match name {
            _ if constant => {
                let numbers = [a, b].map(|n| Box::new(Expr::Number(n)));
                let [first, second] = numbers;
                self.scalar(name, a, &Expr::Func2(name.into(), first, second))
            }
            "MIN" => Ok(if a < b { left } else { right }),
            "MAX" => Ok(if a > b { left } else { right }),
            _ => Err(unsupported(name)),
        }
    }

    /// Functions of numbers, parameters and time keep their usual evaluation.
    fn scalar(&self, name: &str, argument: f64, call: &Expr) -> Result<Dual> {
        call.evaluate_bounded(&self.source.context)
            .filter(|value| !value.is_nan())
            .map(Dual::constant)
            .ok_or_else(|| undefined(name, argument))
    }
}

fn undefined(name: &str, argument: f64) -> Fault {
    Fault::Domain(format!("function '{name}' has no value at {argument:e}"))
}

fn unsupported(name: &str) -> Fault {
    Fault::Invalid(
        refusal(name)
            .unwrap_or_else(|| format!("unsupported function '{name}' of a circuit quantity")),
    )
}

/// A base below this is zero within the voltage tolerance. Its odd powers from
/// the third on are then the same with either sign.
const ZERO_BASE: f64 = 1e-6;

/// ngspice 44.2 takes the magnitude of a negative base or keeps its sign,
/// depending on its mode. Both agree for an even whole exponent only. A constant
/// exponent of 1 keeps the sign, as in the LTspice mode.
fn power(base: Dual, exponent: Dual) -> Result<Dual> {
    let (x, y) = (base.value, exponent.value);
    if exponent.is_constant() && y == 1.0 {
        // This is the base itself, with its sign, as in a linear source.
        return Ok(base);
    }
    let whole = exponent.is_constant() && y.fract() == 0.0;
    if base.is_constant() && exponent.is_constant() {
        let value = x.powf(y);
        return if value.is_nan() {
            Err(Fault::Domain(format!("({x:e})^{y} has no value")))
        } else {
            Ok(Dual::constant(value))
        };
    }
    if x == 0.0 && y < 0.0 {
        return Err(Fault::Domain("division by zero".into()));
    }
    if x < 0.0 && !(whole && (y % 2.0 == 0.0 || y >= 3.0 && x > -ZERO_BASE)) {
        return Err(Fault::Domain(format!(
            "({x:e})^{y} has a negative base, whose meaning depends on the mode of ngspice 44.2. \
             Write abs(x)^y, or sgn(x)*abs(x)^y"
        )));
    }
    let value = x.powf(y);
    let by_base = if y == 0.0 { 0.0 } else { y * x.powf(y - 1.0) };
    // The slope by the exponent vanishes at a base of zero.
    let by_exponent = if value == 0.0 { 0.0 } else { value * x.ln() };
    Ok(base.combine(exponent, value, by_base, by_exponent))
}

#[cfg(test)]
mod tests;
