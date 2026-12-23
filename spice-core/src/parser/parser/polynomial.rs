//! `POLY(n)` forms of the E, F, G and H cards. Only the constant and the n
//! linear terms are supported, as an affine expression of the controls.
use super::NetlistParser;
use crate::{
    expression::{EvalContext, Expr},
    Result, SpicError,
};
use std::collections::HashMap;

impl NetlistParser<'_> {
    /// Find `POLY (` on an E, F, G or H card. Return the text before the
    /// word and the text after it.
    fn polynomial_operand(fields: &[&str]) -> Option<(String, String)> {
        if !fields
            .first()?
            .starts_with(['E', 'F', 'G', 'H', 'e', 'f', 'g', 'h'])
        {
            return None;
        }
        let text = fields[1..].join(" ");
        let (start, operand) = text.char_indices().find_map(|(start, _)| {
            let word = text.get(start..start + 4)?;
            let (before, operand) = (&text[..start], text[start + 4..].trim_start());
            // A gain can end with a parameter, as in `max(3, poly)`.
            ((start == 0 || before.ends_with(' '))
                && word.eq_ignore_ascii_case("POLY")
                && operand.starts_with('('))
            .then_some((start, operand))
        })?;
        let outputs = text[..start].trim_end();
        // A plain card may end with a node `poly` and a gain in parentheses.
        let gain = operand.ends_with(')') && !operand.trim_end_matches(')').contains(')');
        if gain && outputs.split(' ').count() == 3 {
            return None;
        }
        Some((outputs.to_string(), operand.to_string()))
    }

    pub(crate) fn is_polynomial(fields: &[&str]) -> bool {
        Self::polynomial_operand(fields).is_some()
    }

    /// The coefficients of a card with `POLY(n)`, after its controls.
    pub(super) fn polynomial_coefficients<'a>(card: &'a str, controls: usize) -> Option<&'a str> {
        let start = card.char_indices().find_map(|(start, _)| {
            let word = card.get(start..start + 4)?;
            let operand = card[start + 4..].trim_start();
            (card[..start].ends_with(char::is_whitespace)
                && word.eq_ignore_ascii_case("POLY")
                && operand.starts_with('('))
            .then_some(start + 4)
        })?;
        let (order, mut rest) = card[start..].trim_start()[1..].split_once(')')?;
        let words = order.trim().parse::<usize>().ok()?.checked_mul(controls)?;
        let separator = |c: char| c.is_whitespace() || matches!(c, '(' | ')' | ',');
        for _ in 0..words.min(card.len()) {
            rest = rest.trim_start_matches(separator);
            rest = &rest[rest.find(separator).unwrap_or(rest.len())..];
        }
        Some(rest)
    }

    /// Parse a polynomial source into the value of its output, which is a
    /// current for F and G. Return `None` for any other card.
    pub(crate) fn polynomial_source(
        fields: &[&str],
        params: &HashMap<String, f64>,
    ) -> Option<Result<(bool, Expr)>> {
        let (outputs, text) = Self::polynomial_operand(fields)?;
        let name = fields[0];
        let kind = name.as_bytes()[0].to_ascii_uppercase();
        let source = if outputs.split(' ').count() != 2 {
            Err("write two output nodes before POLY".into())
        } else {
            polynomial(&text, matches!(kind, b'E' | b'G'), params)
        };
        let output = source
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
        if !is_single_value(operand) {
            return Err(format!("write the coefficient '{operand}' in braces"));
        }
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

/// A number, a parameter, or an expression in braces or quotes. Of bare
/// arithmetic such as `10-5`, ngspice reads only the leading number.
fn is_single_value(mut operand: &str) -> bool {
    while let Some(value) = operand
        .strip_prefix('(')
        .and_then(|text| text.strip_suffix(')'))
    {
        operand = value.trim();
    }
    let inner = |open: char, close: char| operand.strip_prefix(open)?.strip_suffix(close);
    if let Some(expression) = inner('{', '}') {
        // The first brace must close at the end, unlike in `{a}-{b}`.
        let mut depth = 0;
        return expression.chars().all(|c| {
            depth += i32::from(c == '{') - i32::from(c == '}');
            depth >= 0
        });
    }
    if let Some(expression) = inner('\'', '\'') {
        return !expression.contains('\'');
    }
    let mut rest = operand.strip_prefix(['+', '-']).unwrap_or(operand);
    let number = rest.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.');
    if number.len() < rest.len() {
        // Only an exponent right after the digits may carry a sign.
        rest = number;
        if let Some(exponent) = rest.strip_prefix(['e', 'E']) {
            rest = exponent.strip_prefix(['+', '-']).unwrap_or(exponent);
        }
    }
    rest.chars()
        .all(|c| c.is_alphanumeric() || matches!(c, '.' | '_'))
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
