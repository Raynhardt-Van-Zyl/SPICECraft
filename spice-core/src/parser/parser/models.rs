use crate::{
    expression::EvalContext,
    netlist::{ComponentPayload, ModelSpec},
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

    pub(crate) fn jfet_instance(
        name: &str,
        operands: &[&str],
        params: &HashMap<String, f64>,
    ) -> Result<ComponentPayload> {
        // The model follows the three J pins. Older decks can include an
        // extra ground placeholder before the model, e.g. J1 d g 0 0 NJFET.
        let operands = match operands {
            ["0", model, ..] if !model.contains('=') => &operands[1..],
            _ => operands,
        };
        let Some((model, options)) = operands.split_first() else {
            return Ok(ComponentPayload::Jfet { model: None });
        };
        if model.contains('=') {
            return Err(SpicError::Parse(format!(
                "JFET '{name}' requires a model before '{model}'"
            )));
        }
        let model = model.to_uppercase();
        let options = options.join(" ");
        let (positional, mut rest) = super::values::split_assignment_operand(&options);
        let mut area = (!positional.is_empty()).then_some(positional);
        let mut multiplier = None;
        while !rest.is_empty() {
            let Some((key, value, remaining)) = super::values::split_assignment(rest) else {
                return Err(SpicError::Parse(format!(
                    "malformed JFET options '{rest}' for '{name}'"
                )));
            };
            match key.to_ascii_uppercase().as_str() {
                "AREA" if area.is_none() => area = Some(value),
                "M" if multiplier.is_none() => multiplier = Some(value),
                _ => {
                    return Err(SpicError::Parse(format!(
                        "unknown or repeated JFET option '{key}' for '{name}'"
                    )))
                }
            }
            rest = remaining;
        }
        let positive = |key: &str, operand: Option<&str>| -> Result<f64> {
            let Some(operand) = operand else {
                return Ok(1.0);
            };
            Self::scalar_value(operand, params)
                .ok()
                .filter(|value| value.is_finite() && *value > 0.0)
                .ok_or_else(|| {
                    SpicError::Parse(format!(
                        "invalid JFET {key}='{operand}' for '{name}', expected a positive scalar"
                    ))
                })
        };
        let area = positive("AREA", area)?;
        let multiplier = positive("M", multiplier)?;
        Ok(if area == 1.0 && multiplier == 1.0 {
            ComponentPayload::Jfet { model: Some(model) }
        } else {
            ComponentPayload::ScaledJfet {
                model,
                area,
                multiplier,
            }
        })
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
        parameters: model_parameters(name, kind, assignments, context)?,
        source_line: line.to_string(),
    })
}

fn model_parameters(
    name: &str,
    kind: &str,
    mut assignments: &str,
    context: &EvalContext,
) -> Result<HashMap<String, f64>> {
    let mut parameters = HashMap::new();
    let bjt = kind.eq_ignore_ascii_case("NPN") || kind.eq_ignore_ascii_case("PNP");
    let resistor = kind.eq_ignore_ascii_case("R") || kind.eq_ignore_ascii_case("RES");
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
        let key = key.to_uppercase();
        // Resolve aliases while assignment order is available. Keep the
        // final authored spelling in the typed map.
        let other = match key.as_str() {
            "VA" if bjt => Some("VAF"),
            "VAF" if bjt => Some("VA"),
            "VB" if bjt => Some("VAR"),
            "VAR" if bjt => Some("VB"),
            "TC" if resistor => Some("TC1"),
            "TC1" if resistor => Some("TC"),
            _ => None,
        };
        if let Some(other) = other {
            parameters.remove(other);
        }
        parameters.insert(key, value);
        assignments = remaining;
    }

    Ok(parameters)
}
