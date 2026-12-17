use crate::{expression::EvalContext, netlist::ModelSpec, Result, SpicError};
use std::collections::HashMap;

impl<'a> super::NetlistParser<'a> {
    pub(crate) fn parse_assignments(
        parts: &[&str],
        params: &HashMap<String, f64>,
    ) -> Vec<(String, f64)> {
        parts
            .iter()
            .filter_map(|part| {
                let cleaned = part.trim_matches(|c| c == '(' || c == ')');
                let (key, value) = cleaned.split_once('=')?;
                Some((
                    key.trim().to_uppercase(),
                    Self::eval_param_value(value, params),
                ))
            })
            .collect()
    }

    pub(crate) fn jfet_instance_model(
        name: &str,
        operands: &[&str],
        params: &HashMap<String, f64>,
    ) -> Result<Option<String>> {
        // The model follows the three J pins. Older decks can include an
        // extra ground placeholder before the model, e.g. J1 d g 0 0 NJFET.
        let operands = match operands {
            ["0", model, ..] if !model.contains('=') => &operands[1..],
            _ => operands,
        };
        let Some((model, options)) = operands.split_first() else {
            return Ok(None);
        };
        if model.contains('=') {
            return Err(SpicError::Parse(format!(
                "JFET '{name}' requires a model before '{model}'"
            )));
        }
        // Area and parallel-device scaling affect all currents. Retain only
        // explicit defaults until those instance parameters are implemented.
        let mut area = false;
        let mut multiplier = false;
        for (index, option) in options.iter().enumerate() {
            let invalid = || {
                SpicError::Parse(format!(
                    "unsupported JFET option '{option}' for '{name}' (only AREA=1 or M=1)"
                ))
            };
            let (key, value) = match option.split_once('=') {
                Some(pair) => pair,
                None if index == 0 => ("AREA", *option),
                _ => return Err(invalid()),
            };
            let used = match key.to_ascii_uppercase().as_str() {
                "AREA" => &mut area,
                "M" => &mut multiplier,
                _ => return Err(invalid()),
            };
            if *used || Self::scalar_value(value, params) != Ok(1.0) {
                return Err(invalid());
            }
            *used = true;
        }
        Ok(Some(model.to_uppercase()))
    }

    pub(super) fn parse_models(
        lines: &[&str],
        params: &HashMap<String, f64>,
    ) -> Result<Vec<ModelSpec>> {
        if lines.is_empty() {
            return Ok(Vec::new());
        }
        let context = EvalContext {
            params: params.clone(),
            ..EvalContext::default()
        };
        lines
            .iter()
            .map(|line| parse_model_spec(line, &context))
            .collect()
    }
}

fn parse_model_spec(line: &str, context: &EvalContext) -> Result<ModelSpec> {
    let statement = line.split_once(';').map_or(line, |(s, _)| s).trim();
    let header = statement
        .split_once(char::is_whitespace)
        .map_or("", |(_, tail)| tail.trim());
    let (name, body) = header.split_once(char::is_whitespace).ok_or_else(|| {
        SpicError::Parse(format!(
            ".MODEL needs a name and device type: '{statement}'"
        ))
    })?;
    let body = body.trim_start();
    let (kind, assignments) = body.split_at(
        body.find(|c: char| c == '(' || c.is_whitespace())
            .unwrap_or(body.len()),
    );
    if kind.is_empty() || kind.contains(['=', ')', ',']) {
        return Err(SpicError::Parse(format!(
            "invalid device type in .MODEL '{name}'"
        )));
    }
    let mut assignments = assignments.trim_start();
    if let Some(inner) = assignments.strip_prefix('(') {
        assignments = inner
            .strip_suffix(')')
            .ok_or_else(|| {
                SpicError::Parse(format!("unterminated parameter list in .MODEL '{name}'"))
            })?
            .trim();
    }

    Ok(ModelSpec {
        name: name.to_string(),
        kind: kind.to_string(),
        parameters: model_parameters(name, assignments, context)?,
        source_line: line.to_string(),
    })
}

fn model_parameters(
    name: &str,
    mut assignments: &str,
    context: &EvalContext,
) -> Result<HashMap<String, f64>> {
    let mut parameters = HashMap::new();
    while !assignments.is_empty() {
        let (key, operand, remaining) =
            super::values::split_assignment(assignments).ok_or_else(|| {
                SpicError::Parse(format!(
                    "expected parameter assignment in .MODEL '{name}': '{assignments}'"
                ))
            })?;
        if key.is_empty()
            || key.contains(char::is_whitespace)
            || key.contains([',', '(', ')', '{', '}'])
        {
            return Err(SpicError::Parse(format!(
                "invalid parameter '{key}' in .MODEL '{name}'"
            )));
        }

        let value = super::NetlistParser::constant_expression(operand)
            .and_then(|expression| expression.evaluate_constant(context))
            .map_err(|error| {
                SpicError::Parse(format!(
                    ".MODEL '{name}' parameter {key}='{operand}': {error}"
                ))
            })?;
        parameters.insert(key.to_uppercase(), value);
        assignments = remaining;
    }

    Ok(parameters)
}
