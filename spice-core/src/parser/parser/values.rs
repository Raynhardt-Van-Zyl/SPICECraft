use crate::expression::{
    evaluate_with_params, parse_behavioral_checked, parse_behavioral_expr, EvalContext, Expr,
};
use std::{borrow::Cow, collections::HashMap};

impl<'a> super::NetlistParser<'a> {
    pub(crate) fn finite_literal(operand: &str) -> Option<f64> {
        let value = match parse_behavioral_expr(operand)? {
            Expr::Number(value) => value,
            Expr::Neg(ref value) => match **value {
                Expr::Number(value) => -value,
                _ => return None,
            },
            _ => return None,
        };
        value.is_finite().then_some(value)
    }

    pub(crate) fn split_line(line: &str) -> Vec<&str> {
        line.split_whitespace().filter(|s| !s.is_empty()).collect()
    }

    pub(crate) fn split_line_before_comment(line: &str) -> Vec<&str> {
        Self::split_line(
            line.split_once(';')
                .map_or(line, |(statement, _)| statement),
        )
    }

    /// Split V(p) or V(p,n) from optional following arguments. Preserve
    /// node spelling, and let callers decide which suffixes they accept.
    pub(crate) fn voltage_probe(text: &str) -> Option<(&str, Option<&str>, &str)> {
        let (arguments, tail) = text
            .strip_prefix(['V', 'v'])?
            .trim_start()
            .strip_prefix('(')?
            .split_once(')')?;
        let mut names = arguments.split(',').map(str::trim);
        let first = names.next()?;
        let second = names.next();
        if names.next().is_some()
            || [Some(first), second].into_iter().flatten().any(|name| {
                name.is_empty()
                    || name.contains(['(', ')', '=', '{', '}', '\'', '"'])
                    || name.contains(|c: char| c.is_whitespace() || c.is_control())
            })
        {
            return None;
        }
        Some((first, second, tail))
    }

    pub fn parse_value(s: &str) -> f64 {
        let s = s.trim();
        crate::decimal::legacy_value(s)
            .or_else(|| s.parse().ok())
            .unwrap_or_default()
    }

    pub(crate) fn eval_param_value(s: &str, params: &HashMap<String, f64>) -> f64 {
        if Self::looks_like_spice_number(s) {
            return Self::parse_value(s);
        }
        if let Some(value) = evaluate_with_params(s, params) {
            return value;
        }
        Self::parse_value(s)
    }

    pub(crate) fn looks_like_spice_number(s: &str) -> bool {
        let trimmed = s.trim();
        trimmed
            .chars()
            .next()
            .map(|c| c.is_ascii_digit() || c == '.' || c == '+' || c == '-')
            .unwrap_or(false)
            && trimmed.chars().any(|c| c.is_ascii_alphabetic())
    }

    /// Parse an entire scalar operand. Retain the same expression for
    /// parameter sweeps that is evaluated in the nominal circuit.
    pub(crate) fn constant_expression(operand: &str) -> std::result::Result<Expr, String> {
        let operand = match operand.strip_prefix('\'') {
            Some(quoted) => quoted
                .strip_suffix('\'')
                .ok_or("unterminated quoted expression")?
                .trim(),
            None => operand,
        };
        if let Some(value) = crate::decimal::literal_value(operand) {
            return Ok(Expr::Number(value));
        }
        parse_behavioral_checked(operand)
            .map_err(|error| error.to_string())?
            .ok_or_else(|| "expected a finite scalar or parameter expression".into())
    }

    pub(super) fn scalar_value(
        operand: &str,
        params: &HashMap<String, f64>,
    ) -> std::result::Result<f64, String> {
        match Self::constant_expression(operand)? {
            // Avoid copying the parameter table for every literal device value.
            Expr::Number(value) if value.is_finite() => Ok(value),
            expression => expression.evaluate_constant(&EvalContext {
                params: params.clone(),
                ..EvalContext::default()
            }),
        }
    }

    pub(crate) fn passive_operand<'s>(parts: &[&'s str]) -> Cow<'s, str> {
        // Legacy "R1 a b 0 2k" has a literal zero placeholder. Never
        // substitute the final token for an unknown or zero-valued global.
        let operands = match &parts[3..] {
            [zero, next, ..]
                if !next.starts_with(['*', '/', '^', '+', '-'])
                    && Self::finite_literal(zero) == Some(0.0) =>
            {
                &parts[4..]
            }
            operands => operands,
        };
        match operands {
            [one] => Cow::Borrowed(one),
            _ => Cow::Owned(operands.join(" ")),
        }
    }

    pub(crate) fn parse_passive_value(
        parts: &[&str],
        params: &HashMap<String, f64>,
    ) -> crate::Result<f64> {
        let operand = Self::passive_operand(parts);
        Self::scalar_value(&operand, params).map_err(|error| {
            crate::SpicError::Parse(format!(
                "invalid passive value '{operand}' for '{}': {error}",
                parts[0]
            ))
        })
    }

    pub(crate) fn parse_controlled_gain(
        parts: &[&str],
        start: usize,
        params: &HashMap<String, f64>,
    ) -> crate::Result<f64> {
        let operand = parts[start..].join(" ");
        Self::scalar_value(&operand, params).map_err(|error| {
            crate::SpicError::Parse(format!(
                "invalid gain '{operand}' for '{}': {error}",
                parts[0]
            ))
        })
    }

    pub(super) fn parse_param_line(
        line: &str,
        params: &mut HashMap<String, f64>,
    ) -> crate::Result<Vec<String>> {
        let statement = line.split_once(';').map_or(line, |(line, _)| line);
        let mut remaining = statement
            .split_once(char::is_whitespace)
            .map_or("", |(_, rest)| rest.trim());
        let mut declarations = Vec::new();
        while !remaining.is_empty() {
            let (key, operand, rest) = split_assignment(remaining).ok_or_else(|| {
                crate::SpicError::Parse(format!("expected .PARAM assignment, found '{remaining}'"))
            })?;
            if key.is_empty() || key.contains(char::is_whitespace) {
                return Err(crate::SpicError::Parse(format!(
                    "invalid .PARAM name '{key}'"
                )));
            }
            let value = Self::scalar_value(operand, params).map_err(|error| {
                crate::SpicError::Parse(format!("invalid .PARAM {key}='{operand}': {error}"))
            })?;
            params.insert(key.to_uppercase(), value);
            declarations.push(format!("{key}={operand}"));
            remaining = rest;
        }
        Ok(declarations)
    }
}

// An equals sign starts another assignment. Scan back over its key so
// spaces and commas inside .PARAM and .MODEL expressions stay in the value.
pub(super) fn split_assignment(text: &str) -> Option<(&str, &str, &str)> {
    let (key, rest) = text.split_once('=')?;
    let (operand, remaining) = split_assignment_operand(rest);
    Some((key.trim(), operand, remaining))
}

// A positional area can precede the named assignments on a JFET card.
pub(super) fn split_assignment_operand(rest: &str) -> (&str, &str) {
    let split = match rest.find('=') {
        Some(next) => rest[..next]
            .trim_end()
            .trim_end_matches(|c: char| !c.is_whitespace() && c != ',')
            .len(),
        None => rest.len(),
    };
    let (operand, remaining) = rest.split_at(split);
    let operand = operand.trim();
    let operand = operand.strip_suffix(',').unwrap_or(operand).trim_end();
    (operand, remaining.trim_start())
}
