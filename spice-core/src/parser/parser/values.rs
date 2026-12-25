use crate::expression::{
    evaluate_with_params, parse_behavioral_expr, parse_constant_checked, EvalContext, Expr,
};
use crate::netlist::{ComponentPayload, SwitchControlSpec};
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
        parse_constant_checked(operand)
            .map_err(|error| error.to_string())?
            .ok_or_else(|| "expected a finite scalar or parameter expression".into())
    }

    pub(crate) fn scalar_value(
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

    pub(crate) fn passive_operands<'s>(
        parts: &[&'s str],
    ) -> crate::Result<(Cow<'s, str>, Option<String>)> {
        let operands = &parts[3..];
        // Split before interpreting a leading zero. In "C1 a b 0 IC=-2"
        // the zero is the capacitance, not a placeholder for another value.
        let (operands, initial) = if let Some(eq) = operands.iter().position(|s| s.contains('=')) {
            let index = if operands[eq].starts_with('=') {
                eq.saturating_sub(1)
            } else {
                eq
            };
            let assignment = operands[index..].join(" ");
            let (key, initial) = assignment.split_once('=').unwrap();
            if index == 0
                || !parts[0].starts_with(['C', 'c', 'L', 'l'])
                || !key.trim().eq_ignore_ascii_case("IC")
                || initial.trim().is_empty()
                || initial.contains('=')
            {
                return Err(crate::SpicError::Parse(format!(
                    "invalid option '{assignment}' on '{}': only C and L accept a single IC after the value",
                    parts[0]
                )));
            }
            (&operands[..index], Some(initial.trim().to_owned()))
        } else {
            (operands, None)
        };
        Ok((Self::passive_value(operands), initial))
    }

    pub(super) fn passive_value<'s>(operands: &[&'s str]) -> Cow<'s, str> {
        // Legacy "R1 a b 0 2k" has a literal zero placeholder. Never
        // substitute the final token for an unknown or zero-valued global.
        let operands = match operands {
            [zero, next, ..]
                if !next.starts_with(['*', '/', '^', '+', '-'])
                    && Self::finite_literal(zero) == Some(0.0) =>
            {
                &operands[1..]
            }
            operands => operands,
        };
        match operands {
            [one] => Cow::Borrowed(one),
            _ => Cow::Owned(operands.join(" ")),
        }
    }

    pub(crate) fn parse_passive(
        parts: &[&str],
        params: &HashMap<String, f64>,
    ) -> crate::Result<(f64, Option<f64>)> {
        let (operand, initial) = Self::passive_operands(parts)?;
        let read = |label: &str, text: &str| {
            Self::scalar_value(text, params).map_err(|error| {
                crate::SpicError::Parse(format!(
                    "invalid {label} '{text}' for '{}': {error}",
                    parts[0]
                ))
            })
        };
        Ok((
            read("passive value", &operand)?,
            initial.as_deref().map(|ic| read("IC", ic)).transpose()?,
        ))
    }

    pub(crate) fn parse_coupling(
        parts: &[&str],
        params: &HashMap<String, f64>,
    ) -> crate::Result<f64> {
        let name = parts[0];
        if parts.len() < 4 {
            return Err(crate::SpicError::Parse(format!(
                "'{name}' requires two inductor names and a coupling coefficient"
            )));
        }
        let operand = parts[3..].join(" ");
        let coupling = Self::scalar_value(&operand, params).map_err(|error| {
            crate::SpicError::Parse(format!(
                "invalid coupling '{operand}' for '{name}': {error}"
            ))
        })?;
        if !(-1.0..=1.0).contains(&coupling) {
            return Err(crate::SpicError::Parse(format!(
                "coupling '{operand}' for '{name}' must be between -1 and 1"
            )));
        }
        Ok(coupling)
    }

    /// The optional ON flag follows the model name. Strict input refuses
    /// any other option, while compatibility input ignores it.
    pub(crate) fn switch_starts_on(fields: &[&str], index: usize) -> bool {
        fields.get(index).is_some_and(|field| {
            let flag = field.split(';').next().unwrap_or_default();
            flag.eq_ignore_ascii_case("ON")
        })
    }

    pub(crate) fn switch_payload(
        fields: &[&str],
        model: usize,
        control: SwitchControlSpec,
    ) -> ComponentPayload {
        let starts_on = Self::switch_starts_on(fields, model + 1);
        let model = fields[model].to_uppercase();
        if starts_on {
            ComponentPayload::InitiallyOnSwitch { model, control }
        } else {
            ComponentPayload::Switch { model, control }
        }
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

    /// Split `NAME=value` assignments at the names. `label` describes them
    /// in errors. Stop after the first error.
    pub(crate) fn assignments<'s>(
        text: &'s str,
        label: &'s str,
    ) -> impl Iterator<Item = std::result::Result<(&'s str, &'s str), String>> {
        let mut remaining = text.trim();
        std::iter::from_fn(move || {
            if remaining.is_empty() {
                return None;
            }
            let Some((key, operand, rest)) = split_assignment(remaining) else {
                let found = std::mem::take(&mut remaining);
                return Some(Err(format!("expected {label} assignment, found '{found}'")));
            };
            remaining = rest;
            if key.is_empty() || key.contains(char::is_whitespace) {
                remaining = "";
                return Some(Err(format!("invalid {label} name '{key}'")));
            }
            Some(Ok((key, operand)))
        })
    }

    pub(super) fn parse_param_line(
        line: &str,
        params: &mut HashMap<String, f64>,
    ) -> crate::Result<Vec<String>> {
        let statement = line.split_once(';').map_or(line, |(line, _)| line);
        let operands = statement
            .split_once(char::is_whitespace)
            .map_or("", |(_, rest)| rest);
        let mut declarations = Vec::new();
        for assignment in Self::assignments(operands, ".PARAM") {
            let (key, operand) = assignment.map_err(crate::SpicError::Parse)?;
            let value = Self::scalar_value(operand, params).map_err(|error| {
                crate::SpicError::Parse(format!("invalid .PARAM {key}='{operand}': {error}"))
            })?;
            params.insert(key.to_uppercase(), value);
            declarations.push(format!("{key}={operand}"));
        }
        Ok(declarations)
    }

    pub(super) fn parse_initial_voltages(
        line: &str,
        params: &HashMap<String, f64>,
        entries: &mut Vec<(String, f64)>,
        offsets: &mut Vec<usize>,
    ) -> crate::Result<()> {
        let statement = line.split_once(';').map_or(line, |(line, _)| line);
        let mut remaining = statement
            .split_once(char::is_whitespace)
            .map_or("", |(_, rest)| rest.trim());
        let invalid = || {
            crate::SpicError::Parse(format!(
                ".IC expects V(node)=value assignments in '{statement}'"
            ))
        };
        loop {
            let Some((node, None, tail)) = Self::voltage_probe(remaining) else {
                return Err(invalid());
            };
            let value = tail
                .trim_start()
                .strip_prefix('=')
                .ok_or_else(invalid)?
                .trim_start();
            // A separator followed by V( starts the next assignment. Keep
            // spaces and commas inside scalar expressions such as min(a, b).
            let next = value.match_indices(['v', 'V']).find_map(|(at, _)| {
                (value[..at].ends_with(|c: char| c.is_whitespace() || c == ',')
                    && value[at + 1..].trim_start().starts_with('('))
                .then_some(at)
            });
            let operand = match next {
                Some(at) => {
                    remaining = &value[at..];
                    let operand = value[..at].trim_end();
                    operand.strip_suffix(',').unwrap_or(operand).trim_end()
                }
                None => value,
            };
            let voltage = Self::scalar_value(operand, params).map_err(|error| {
                crate::SpicError::Parse(format!("invalid .IC V({node})='{operand}': {error}"))
            })?;
            entries.push((node.to_owned(), voltage));
            offsets.push(line.substr_range(node).map_or(0, |range| range.start));
            if next.is_none() {
                return Ok(());
            }
        }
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
