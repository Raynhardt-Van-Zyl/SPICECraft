use super::{
    types::ResistorOperands,
    values::{split_assignment, split_assignment_operand},
    NetlistParser,
};
use crate::{netlist::ResistorSpec, Result, SpicError};
use std::{borrow::Cow, collections::HashMap};

impl NetlistParser<'_> {
    pub(crate) fn parse_resistor(
        parts: &[&str],
        params: &HashMap<String, f64>,
        declared: impl Fn(&str) -> bool,
    ) -> Result<ResistorSpec> {
        let (operand, tc1, tc2) = resistor_fields(parts, |key, text| {
            Self::scalar_value(text, params).map_err(|error| {
                SpicError::Parse(format!(
                    "invalid {key} '{text}' for '{}': {error}",
                    parts[0]
                ))
            })
        })?;

        // A parameter can share a name with a model. Prefer a complete
        // scalar expression, even when it spans several fields.
        let (value, model) = match Self::scalar_value(&operand, params) {
            Ok(value) => (value, None),
            Err(error) => {
                let last = operand
                    .rsplit_once(' ')
                    .map(|(value, model)| (model, value));
                let first = operand.split_once(' ');
                [last, first]
                    .into_iter()
                    .flatten()
                    .find_map(|(name, value)| {
                        if !declared(name) {
                            return None;
                        }
                        let value = Self::scalar_value(value, params).ok()?;
                        Some((value, Some(name.to_uppercase())))
                    })
                    .ok_or_else(|| {
                        SpicError::Parse(format!(
                            "invalid passive value '{operand}' for '{}': {error}",
                            parts[0]
                        ))
                    })?
            }
        };
        Ok(ResistorSpec {
            value,
            model,
            tc1,
            tc2,
        })
    }

    /// Use the nominal parser's model choice to disambiguate parameter names.
    pub(crate) fn resistor_operands(
        parts: &[&str],
        model: Option<&str>,
    ) -> Result<ResistorOperands> {
        let (value, tc1, tc2) = resistor_fields(parts, |_, text| Ok(text.to_owned()))?;
        let value = match model {
            Some(model) => value
                .rsplit_once(' ')
                .filter(|(_, last)| last.eq_ignore_ascii_case(model))
                .map(|(operand, _)| operand)
                .or_else(|| {
                    value
                        .split_once(' ')
                        .filter(|(first, _)| first.eq_ignore_ascii_case(model))
                        .map(|(_, operand)| operand)
                })
                .ok_or_else(|| {
                    SpicError::Parse(format!(
                        "missing model '{model}' in resistor '{}'",
                        parts[0]
                    ))
                })?
                .to_owned(),
            None => value.into_owned(),
        };
        Ok(ResistorOperands { value, tc1, tc2 })
    }
}

// Parse each coefficient before replacing an earlier assignment. A later
// override must not hide a malformed expression in a nominal deck.
fn resistor_fields<'a, T>(
    parts: &[&'a str],
    read: impl Fn(&str, &str) -> Result<T>,
) -> Result<(Cow<'a, str>, Option<T>, Option<T>)> {
    let [name, _, _, operands @ ..] = parts else {
        return Err(SpicError::Parse("incomplete resistor card".into()));
    };
    if !operands.iter().any(|field| field.contains('=')) {
        return Ok((NetlistParser::passive_value(operands), None, None));
    }
    let text = operands.join(" ");
    let (value, mut options) = split_assignment_operand(&text);
    if value.is_empty() {
        return Err(SpicError::Parse(format!(
            "resistor '{name}' requires a value before its options"
        )));
    }
    let value = NetlistParser::passive_value(&NetlistParser::split_line(value)).into_owned();
    let mut tc1 = None;
    let mut tc2 = None;
    while !options.is_empty() {
        let (key, operand, rest) = split_assignment(options).ok_or_else(|| {
            SpicError::Parse(format!(
                "expected a resistor option for '{name}': '{options}'"
            ))
        })?;
        let target = match key.to_ascii_uppercase().as_str() {
            "TC" | "TC1" => &mut tc1,
            "TC2" => &mut tc2,
            _ => {
                return Err(SpicError::Parse(format!(
                    "unsupported resistor option '{key}' for '{name}'"
                )))
            }
        };
        *target = Some(read(key, operand)?);
        options = rest;
    }
    Ok((Cow::Owned(value), tc1, tc2))
}
