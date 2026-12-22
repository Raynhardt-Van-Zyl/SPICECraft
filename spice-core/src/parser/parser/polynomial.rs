//! `POLY(n)` forms of the E, F, G and H cards. Only the constant and the n
//! linear terms are supported, as an affine expression of the controls.
use super::NetlistParser;
use crate::{
    expression::{EvalContext, Expr},
    Result, SpicError,
};
use std::collections::HashMap;

impl NetlistParser<'_> {
    /// Return the operand after `POLY` of a polynomial E, F, G or H card.
    fn polynomial_operand(fields: &[&str]) -> Option<String> {
        if !fields
            .first()?
            .starts_with(['E', 'F', 'G', 'H', 'e', 'f', 'g', 'h'])
        {
            return None;
        }
        let first = fields.get(3)?;
        if !first
            .get(..4)
            .is_some_and(|word| word.eq_ignore_ascii_case("POLY"))
        {
            return None;
        }
        let text = fields[3..].join(" ")[4..].trim_start().to_string();
        text.starts_with('(').then_some(text)
    }

    pub(crate) fn is_polynomial(fields: &[&str]) -> bool {
        Self::polynomial_operand(fields).is_some()
    }

    /// Parse a polynomial source into the value of its output, which is a
    /// current for F and G. Return `None` for any other card.
    pub(crate) fn polynomial_source(
        fields: &[&str],
        params: &HashMap<String, f64>,
    ) -> Option<Result<(bool, Expr)>> {
        let text = Self::polynomial_operand(fields)?;
        let name = fields[0];
        let kind = name.as_bytes()[0].to_ascii_uppercase();
        let output = polynomial(&text, matches!(kind, b'E' | b'G'), params)
            .map(|value| (matches!(kind, b'F' | b'G'), value))
            .map_err(|message| SpicError::Parse(format!("POLY source '{name}': {message}")));
        Some(output)
    }
}

fn polynomial(
    text: &str,
    voltages: bool,
    params: &HashMap<String, f64>,
) -> std::result::Result<Expr, String> {
    let (order, mut rest) = text[1..]
        .split_once(')')
        .ok_or("missing ')' after the number of controls")?;
    let order = order
        .trim()
        .parse::<usize>()
        .ok()
        .filter(|&n| n > 0)
        .ok_or_else(|| format!("invalid number of controls '{}'", order.trim()))?;

    // Parentheses and commas around the controls are optional.
    let separator = |c: char| c.is_whitespace() || matches!(c, '(' | ')' | ',');
    let mut control = || {
        rest = rest.trim_start_matches(separator);
        let end = rest.find(separator).unwrap_or(rest.len());
        let (word, tail) = rest.split_at(end);
        rest = tail;
        (!word.is_empty()).then(|| word.to_string())
    };
    let mut terms = vec![];
    for index in 1..=order {
        let term = if voltages {
            control()
                .zip(control())
                .map(|(p, n)| Expr::Sub(Box::new(Expr::VoltageAt(p)), Box::new(Expr::VoltageAt(n))))
        } else {
            control().map(Expr::CurrentAt)
        };
        terms.push(term.ok_or_else(|| format!("control {index} of {order} is missing"))?);
    }

    let context = EvalContext {
        params: params.clone(),
        ..EvalContext::default()
    };
    let rest = rest.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, ')' | ','));
    let mut coefficients = vec![];
    for operand in operands(rest) {
        let expression = NetlistParser::constant_expression(operand)
            .and_then(|e| e.evaluate_constant(&context).map(|value| (e, value)))
            .map_err(|error| format!("invalid coefficient '{operand}': {error}"))?;
        coefficients.push(expression);
    }
    match coefficients.len() {
        0 => return Err("no coefficients".into()),
        // SPICE2 reads the gain here, and ngspice the constant.
        1 if order == 1 => {
            return Err("a single coefficient is ambiguous, write both 'p0 p1'".into());
        }
        _ => {}
    }
    let extra = coefficients.split_off(coefficients.len().min(order + 1));
    if let Some(index) = extra
        .iter()
        .position(|(e, value)| *value != 0. || has_parameter(e))
    {
        return Err(format!(
            "coefficient {} belongs to a nonlinear term, which is unsupported",
            index + order + 2
        ));
    }

    // Keep the tree shallow for sources with many controls.
    let mut coefficients = coefficients.into_iter().map(|(expression, _)| expression);
    let mut sum: Vec<Expr> = coefficients.next().into_iter().collect();
    sum.extend(
        coefficients
            .map(Some)
            .chain(std::iter::repeat_with(|| None))
            .zip(terms)
            .map(|(gain, term)| {
                Expr::Mul(Box::new(gain.unwrap_or(Expr::Number(0.))), Box::new(term))
            }),
    );
    while sum.len() > 1 {
        let mut pairs = sum.into_iter();
        let mut next = vec![];
        while let Some(left) = pairs.next() {
            next.push(match pairs.next() {
                Some(right) => Expr::Add(Box::new(left), Box::new(right)),
                None => left,
            });
        }
        sum = next;
    }
    let sum = sum.remove(0);
    sum.check_limits().map_err(|limit| limit.to_string())?;
    Ok(sum)
}

fn has_parameter(expression: &Expr) -> bool {
    expression
        .evaluate_constant(&EvalContext::default())
        .is_err()
}

/// Split at spaces and commas outside braces, parentheses and quotes.
fn operands(text: &str) -> impl Iterator<Item = &str> {
    let mut depth = 0;
    let mut quoted = false;
    text.split(move |c: char| {
        match c {
            '\'' => quoted = !quoted,
            '(' | '{' if !quoted => depth += 1,
            ')' | '}' if !quoted => depth -= 1,
            _ => {}
        }
        !quoted && depth == 0 && (c.is_whitespace() || c == ',')
    })
    .filter(|part| !part.is_empty())
}
