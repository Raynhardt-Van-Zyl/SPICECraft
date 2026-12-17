use crate::{
    expression::{parse_behavioral_checked, EvalContext},
    netlist::{ModelSpec, ParameterStep},
    Result, SpicError,
};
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
        let (key, rest) = assignments.split_once('=').ok_or_else(|| {
            SpicError::Parse(format!(
                "expected parameter assignment in .MODEL '{name}': '{assignments}'"
            ))
        })?;
        let key = key.trim();
        if key.is_empty()
            || key.contains(char::is_whitespace)
            || key.contains([',', '(', ')', '{', '}'])
        {
            return Err(SpicError::Parse(format!(
                "invalid parameter '{key}' in .MODEL '{name}'"
            )));
        }

        // An equals sign starts another assignment. Scan back over its key
        // so spaces and commas inside expressions stay with the value.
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
        let value = model_value(operand, context).map_err(|error| {
            SpicError::Parse(format!(
                ".MODEL '{name}' parameter {key}='{operand}': {error}"
            ))
        })?;
        parameters.insert(key.to_uppercase(), value);
        assignments = remaining;
    }

    Ok(parameters)
}

fn model_value(operand: &str, context: &EvalContext) -> std::result::Result<f64, String> {
    let operand = match operand.strip_prefix('\'') {
        Some(quoted) => quoted
            .strip_suffix('\'')
            .ok_or("unterminated quoted expression")?
            .trim(),
        None => operand,
    };
    if let Some(value) = ParameterStep::literal_value(operand) {
        return Ok(value);
    }
    // Preserve the literal parser's refusal of overflow and nonzero
    // decimals rounded to zero rather than retrying with a lossy conversion.
    let mantissa = operand.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    if mantissa.parse::<f64>().is_ok() {
        return Err("literal is outside the representable range".into());
    }
    parse_behavioral_checked(operand)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "expected a finite scalar or parameter expression".to_string())?
        .evaluate_constant(context)
}
