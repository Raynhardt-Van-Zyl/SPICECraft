use super::{
    table::{is_table, Table},
    EvalContext, Expr,
};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) enum CircuitReference<'a> {
    Voltage(&'a str),
    Current(&'a str),
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum LowerError {
    /// Another evaluation can still give this expression a tangent.
    #[error("non-affine behavioral expression: {0}")]
    NonAffine(String),
    #[error("{0}")]
    Invalid(String),
}

impl From<&str> for LowerError {
    fn from(message: &str) -> Self {
        Self::Invalid(message.into())
    }
}

impl From<String> for LowerError {
    fn from(message: String) -> Self {
        Self::Invalid(message)
    }
}

type Result<T> = std::result::Result<T, LowerError>;

#[derive(Debug)]
pub(crate) struct AffineExpression<'a> {
    pub(crate) constant: f64,
    pub(crate) coefficients: BTreeMap<CircuitReference<'a>, f64>,
    // Keep canceled references so invalid circuit names still produce diagnostics.
    pub(crate) references: BTreeSet<CircuitReference<'a>>,
}

impl<'a> AffineExpression<'a> {
    fn scalar(constant: f64) -> Result<Self> {
        Self {
            constant,
            coefficients: BTreeMap::new(),
            references: BTreeSet::new(),
        }
        .check_finite()
    }

    fn reference(reference: CircuitReference<'a>) -> Self {
        let coefficients = if reference == CircuitReference::Voltage("0") {
            BTreeMap::new()
        } else {
            BTreeMap::from([(reference, 1.0)])
        };
        Self {
            constant: 0.0,
            coefficients,
            references: BTreeSet::from([reference]),
        }
    }

    fn check_finite(self) -> Result<Self> {
        if self.constant.is_finite() && self.coefficients.values().all(|value| value.is_finite()) {
            Ok(self)
        } else {
            Err("behavioral expression produced a non-finite value or coefficient".into())
        }
    }

    fn require_constant(&self, operation: &str) -> Result<f64> {
        if self.coefficients.is_empty() {
            Ok(self.constant)
        } else {
            Err(LowerError::NonAffine(operation.into()))
        }
    }

    fn add(mut self, other: Self, sign: f64) -> Result<Self> {
        self.constant += sign * other.constant;
        self.references.extend(other.references);
        for (reference, coefficient) in other.coefficients {
            let sum = self.coefficients.entry(reference).or_insert(0.0);
            *sum += sign * coefficient;
            if *sum == 0.0 {
                self.coefficients.remove(&reference);
            }
        }
        self.check_finite()
    }

    fn map_terms(mut self, apply: impl Fn(f64) -> Result<f64>) -> Result<Self> {
        self.constant = apply(self.constant)?;
        for coefficient in self.coefficients.values_mut() {
            *coefficient = apply(*coefficient)?;
        }
        self.check_finite()
    }

    fn scale(mut self, factor: f64) -> Result<Self> {
        if factor == 0.0 {
            self.constant = 0.0;
            self.coefficients.clear();
            return Ok(self);
        }
        self.map_terms(|value| {
            let product = value * factor;
            // A sign change or a unit reference times a subnormal literal is exact.
            if factor.abs() == 1.0 || value.abs() == 1.0 {
                Ok(product)
            } else {
                check_underflow(value, product)
            }
        })
    }

    fn multiply(mut self, mut other: Self) -> Result<Self> {
        if self.coefficients.is_empty() {
            other.references.extend(self.references);
            other.scale(self.constant)
        } else {
            let constant = other.require_constant("product of circuit-dependent terms")?;
            self.references.extend(other.references);
            self.scale(constant)
        }
    }

    fn divide(mut self, divisor: Self) -> Result<Self> {
        let constant = divisor.require_constant("division by a circuit-dependent term")?;
        if constant == 0.0 {
            return Err("division by zero in behavioral expression".into());
        }
        self.references.extend(divisor.references);
        // The reciprocal of a subnormal can overflow even when every quotient is finite.
        self.map_terms(|value| check_underflow(value, value / constant))
    }

    fn power(mut self, exponent: Self) -> Result<Self> {
        let power = exponent.require_constant("circuit-dependent exponent")?;
        self.references.extend(exponent.references);
        if self.coefficients.is_empty() {
            self.constant = self.constant.powf(power);
        } else if power == 0.0 {
            self.coefficients.clear();
            self.constant = 1.0;
        } else if power != 1.0 {
            return Err(LowerError::NonAffine(
                "power of a circuit-dependent term".into(),
            ));
        }
        self.check_finite()
    }
}

fn check_underflow(value: f64, scaled: f64) -> Result<f64> {
    if value != 0.0 && scaled.abs() < f64::MIN_POSITIVE {
        return Err("floating-point underflow in a behavioral expression coefficient".into());
    }
    Ok(scaled)
}

pub(crate) fn uses_circuit_references(expression: &Expr) -> bool {
    match expression {
        Expr::VoltageAt(_) | Expr::CurrentAt(_) => true,
        Expr::Func(name, _) if is_reference_function(name) => true,
        _ => expression.children().any(uses_circuit_references),
    }
}

/// Test for a parameter by its uppercase name.
pub(crate) fn uses_parameter(expression: &Expr, names: &HashSet<String>) -> bool {
    match expression {
        Expr::Parameter(name) | Expr::Var(name) => names.contains(&name.to_uppercase()),
        _ => expression
            .children()
            .any(|child| uses_parameter(child, names)),
    }
}

pub(crate) fn uses_time(expression: &Expr) -> bool {
    match expression {
        Expr::Parameter(name) | Expr::Var(name) => name.eq_ignore_ascii_case("TIME"),
        Expr::Func(name, _) if name.eq_ignore_ascii_case("TIME") => true,
        // Legacy V(TIME) and I(TIME) denote named nodes and branches.
        Expr::Func(name, _) if is_reference_function(name) => false,
        _ => expression.children().any(uses_time),
    }
}

pub(crate) fn lower<'a>(
    expression: &'a Expr,
    params: &HashMap<String, f64>,
    time: f64,
) -> Result<AffineExpression<'a>> {
    expression
        .check_limits()
        .map_err(|error| error.to_string())?;
    lower_in_context(expression, &named_values(expression, params, time))
}

/// The parameters that the expression names. A source is linearized in every
/// trial, so do not copy the parameters of the whole deck each time.
pub(super) fn named_values(
    expression: &Expr,
    params: &HashMap<String, f64>,
    time: f64,
) -> EvalContext {
    fn collect(expression: &Expr, params: &HashMap<String, f64>, named: &mut HashMap<String, f64>) {
        if let Expr::Parameter(name) = expression {
            let name = name.to_uppercase();
            let value = params.get(&name).copied().or_else(|| {
                // Rust callers may have used another case.
                let mut others = params.iter();
                others.find_map(|(other, &value)| (other.to_uppercase() == name).then_some(value))
            });
            if let Some(value) = value {
                named.insert(name, value);
            }
        }
        for child in expression.children() {
            collect(child, params, named);
        }
    }
    let mut context = EvalContext {
        time,
        ..EvalContext::default()
    };
    collect(expression, params, &mut context.params);
    context
}

fn lower_in_context<'a>(
    expression: &'a Expr,
    context: &EvalContext,
) -> Result<AffineExpression<'a>> {
    let lower_operand = |operand| lower_in_context(operand, context);
    match expression {
        Expr::Number(value) => AffineExpression::scalar(*value),
        Expr::Parameter(name) | Expr::Var(name) => {
            let value = expression
                .evaluate(context)
                .ok_or_else(|| format!("unknown parameter or variable '{name}'"))?;
            AffineExpression::scalar(value)
        }
        Expr::VoltageAt(name) => Ok(AffineExpression::reference(CircuitReference::Voltage(name))),
        Expr::CurrentAt(name) => Ok(AffineExpression::reference(CircuitReference::Current(name))),
        Expr::Neg(operand) => lower_operand(operand)?.scale(-1.0),
        Expr::Add(left, right) => lower_operand(left)?.add(lower_operand(right)?, 1.0),
        Expr::Sub(left, right) => lower_operand(left)?.add(lower_operand(right)?, -1.0),
        Expr::Mul(left, right) => lower_operand(left)?.multiply(lower_operand(right)?),
        Expr::Div(left, right) => lower_operand(left)?.divide(lower_operand(right)?),
        Expr::Pow(left, right) => lower_operand(left)?.power(lower_operand(right)?),
        Expr::Func(name, argument) if is_reference_function(name) => {
            let (Expr::Parameter(target) | Expr::Var(target)) = argument.as_ref() else {
                return Err(reference_error(name).into());
            };
            Ok(AffineExpression::reference(legacy_reference(name, target)))
        }
        Expr::Func(name, argument) => lower_function(name, [argument], context, |[value]| {
            Expr::Func(name.clone(), value)
        }),
        Expr::Func2(name, input, points) if is_table(name) => {
            let mut result = lower_operand(input)?;
            let input = result
                .require_constant(&format!("function '{name}' of a circuit-dependent term"))?;
            result.constant = Table::read(name, points, context)?.at(input).0;
            result.check_finite()
        }
        Expr::Func2(name, left, right) => lower_function(name, [left, right], context, |[a, b]| {
            Expr::Func2(name.clone(), a, b)
        }),
        Expr::Func3(name, condition, holds, otherwise) if name.eq_ignore_ascii_case("IF") => {
            let condition = lower_operand(condition)?;
            let choice = condition
                .require_constant(&format!("function '{name}' of a circuit-dependent term"))?;
            // Only the selected branch needs a value at this time.
            let (selected, other) = if choice != 0.0 {
                (holds, otherwise)
            } else {
                (otherwise, holds)
            };
            let mut result = lower_operand(selected)?;
            result.references.extend(condition.references);
            collect_references(other, &mut result.references);
            Ok(result)
        }
        Expr::Func3(name, first, second, third) => {
            lower_function(name, [first, second, third], context, |[a, b, c]| {
                Expr::Func3(name.clone(), a, b, c)
            })
        }
    }
}

pub(super) fn reference_error(name: &str) -> String {
    format!("behavioral reference '{name}' requires a circuit name")
}

pub(super) fn legacy_reference<'a>(function: &str, target: &'a str) -> CircuitReference<'a> {
    if function.eq_ignore_ascii_case("V") {
        CircuitReference::Voltage(target)
    } else {
        CircuitReference::Current(target)
    }
}

/// Every circuit quantity that the expression names.
pub(super) fn collect_references<'a>(
    expression: &'a Expr,
    references: &mut BTreeSet<CircuitReference<'a>>,
) {
    match expression {
        Expr::VoltageAt(name) => {
            references.insert(CircuitReference::Voltage(name));
        }
        Expr::CurrentAt(name) => {
            references.insert(CircuitReference::Current(name));
        }
        Expr::Func(name, argument) if is_reference_function(name) => {
            if let Expr::Parameter(target) | Expr::Var(target) = argument.as_ref() {
                references.insert(legacy_reference(name, target));
            }
        }
        _ => expression
            .children()
            .for_each(|child| collect_references(child, references)),
    }
}

/// How circuit quantities enter an expression over the whole run.
#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
enum Shape {
    Constant,
    Affine,
    Nonlinear,
}

/// Whether the expression is nonlinear in the circuit quantities at any time.
/// `TIME*V(a)*V(b)` is, although it vanishes at time zero.
pub(crate) fn is_nonlinear(expression: &Expr, params: &HashMap<String, f64>) -> bool {
    expression.check_limits().is_ok()
        && uses_circuit_references(expression)
        && shape(expression, params) == Shape::Nonlinear
}

fn shape(expression: &Expr, params: &HashMap<String, f64>) -> Shape {
    if !uses_time(expression) {
        return match lower(expression, params, 0.0) {
            Ok(affine) if affine.coefficients.is_empty() => Shape::Constant,
            Ok(_) => Shape::Affine,
            Err(LowerError::NonAffine(_)) => Shape::Nonlinear,
            // Assembling the equations reports this error.
            Err(LowerError::Invalid(_)) => Shape::Constant,
        };
    }
    let of = |operand| shape(operand, params);
    let scaled = |factor, shape| match factor {
        Shape::Constant => shape,
        _ => Shape::Nonlinear,
    };
    match expression {
        Expr::Neg(operand) => of(operand),
        Expr::Add(left, right) | Expr::Sub(left, right) => of(left).max(of(right)),
        Expr::Mul(left, right) => match (of(left), of(right)) {
            (Shape::Constant, other) | (other, Shape::Constant) => other,
            _ => Shape::Nonlinear,
        },
        Expr::Div(left, right) => scaled(of(right), of(left)),
        Expr::Pow(left, right) => match (of(left), of(right)) {
            (Shape::Constant, Shape::Constant) => Shape::Constant,
            _ => Shape::Nonlinear,
        },
        Expr::Func3(name, condition, holds, otherwise) if name.eq_ignore_ascii_case("IF") => {
            scaled(of(condition), of(holds).max(of(otherwise)))
        }
        _ if uses_circuit_references(expression) => {
            let constant = |child| of(child) == Shape::Constant;
            if expression.children().all(constant) {
                Shape::Constant
            } else {
                Shape::Nonlinear
            }
        }
        _ => Shape::Constant,
    }
}

/// Whether one linear solve cannot settle a source with this expression. A
/// condition on time counts as well, since a transient step can cross it.
pub(crate) fn needs_newton(expression: &Expr, params: &HashMap<String, f64>) -> bool {
    expression.check_limits().is_ok() && (can_jump(expression) || is_nonlinear(expression, params))
}

/// Whether a comparison or a sign can change its result during a run. A table
/// can have a jump too.
fn can_jump(expression: &Expr) -> bool {
    let compares = match expression {
        Expr::Func(name, _) => name == "SGN" || name == "!",
        Expr::Func2(name, ..) => super::is_operator(name) || is_table(name),
        _ => false,
    };
    compares && (uses_time(expression) || uses_circuit_references(expression))
        || expression.children().any(can_jump)
}

pub(super) fn is_reference_function(name: &str) -> bool {
    name.eq_ignore_ascii_case("V") || name.eq_ignore_ascii_case("I")
}

fn lower_function<'a, const N: usize>(
    name: &str,
    arguments: [&'a Expr; N],
    context: &EvalContext,
    call: impl FnOnce([Box<Expr>; N]) -> Expr,
) -> Result<AffineExpression<'a>> {
    let mut values = [0.0; N];
    let mut references = BTreeSet::new();
    for (value, argument) in values.iter_mut().zip(arguments) {
        let argument = lower_in_context(argument, context)?;
        *value =
            argument.require_constant(&format!("function '{name}' of a circuit-dependent term"))?;
        references.extend(argument.references);
    }
    let value = call(values.map(|n| Box::new(Expr::Number(n))))
        .evaluate(context)
        .ok_or_else(|| format!("unsupported behavioral expression function '{name}'"))?;
    AffineExpression {
        constant: value,
        coefficients: BTreeMap::new(),
        references,
    }
    .check_finite()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::expression::parse_behavioral_expr;
    use CircuitReference::{Current, Voltage};

    #[test]
    fn lowers_voltage_difference_current_and_global_parameters() {
        let expression =
            parse_behavioral_expr("2*V(in,return) - I(Xload.Vsense)/4 + BIAS + MAX(1, 3) + TIME")
                .unwrap();
        let lowered = lower(&expression, &HashMap::from([("bias".into(), 2.0)]), 0.0).unwrap();
        assert_eq!(lowered.constant, 5.0);
        assert_eq!(
            lowered.coefficients,
            BTreeMap::from([
                (Voltage("in"), 2.0),
                (Voltage("return"), -2.0),
                (Current("Xload.Vsense"), -0.25)
            ])
        );
    }

    #[test]
    fn cancels_coefficients_and_keeps_reference_names_for_validation() {
        let expression =
            parse_behavioral_expr("(V(n)-V(n))*I(V1) + V(keep)^1 + V(0) + V(check)^0").unwrap();
        let lowered = lower(&expression, &HashMap::new(), 0.0).unwrap();
        assert_eq!(lowered.constant, 1.0);
        assert_eq!(
            lowered.coefficients,
            BTreeMap::from([(Voltage("keep"), 1.0)])
        );
        assert_eq!(
            lowered.references,
            BTreeSet::from([
                Voltage("n"),
                Current("V1"),
                Voltage("keep"),
                Voltage("0"),
                Voltage("check")
            ])
        );
        assert!(uses_circuit_references(&expression));
    }

    #[test]
    fn lowers_constant_functions_after_ground_and_cancellation() {
        let expression =
            parse_behavioral_expr("SIN(V(0)) + IF(1, 3, 4) + ABS(V(in)-V(in))").unwrap();
        let lowered = lower(&expression, &HashMap::new(), 0.0).unwrap();
        assert_eq!(lowered.constant, 3.0);
        assert!(lowered.coefficients.is_empty());
        assert_eq!(
            lowered.references,
            BTreeSet::from([Voltage("0"), Voltage("in")])
        );
    }

    #[test]
    fn identifies_legacy_function_references() {
        for (function, reference) in [("v", Voltage("sense")), ("I", Current("sense"))] {
            let expression = Expr::Func(function.into(), Box::new(Expr::Parameter("sense".into())));
            assert!(uses_circuit_references(&expression));
            let lowered = lower(&expression, &HashMap::new(), 0.0).unwrap();
            assert_eq!(lowered.coefficients, BTreeMap::from([(reference, 1.0)]));
        }
        let expression = Expr::Func("V".into(), Box::new(Expr::Number(1.0)));
        assert!(uses_circuit_references(&expression));
        assert!(lower(&expression, &HashMap::new(), 0.0)
            .unwrap_err()
            .to_string()
            .contains("requires a circuit name"));

        let expression = parse_behavioral_expr("3 + COS(TIME)").unwrap();
        assert!(!uses_circuit_references(&expression));
    }

    #[test]
    fn tells_non_affine_terms_from_invalid_ones() {
        for (source, message) in [
            ("V(in)*I(V1)", "product of circuit-dependent terms"),
            ("V(in)/V(other)", "division by a circuit-dependent term"),
            ("1^V(other)", "circuit-dependent exponent"),
            ("V(in)^2", "power of a circuit-dependent term"),
            ("ABS(V(in))", "function 'ABS' of a circuit-dependent term"),
            ("V(in)/0", "division by zero"),
            ("V(in)+MISSING", "unknown parameter or variable 'MISSING'"),
            ("V(in)*1e308*1e308", "non-finite"),
            ("V(in)+SQRT(-1)", "non-finite"),
        ] {
            let expression = parse_behavioral_expr(source).unwrap();
            let error = lower(&expression, &HashMap::new(), 0.0)
                .unwrap_err()
                .to_string();
            assert!(error.contains(message), "{source}: {error}");
        }
    }
}
