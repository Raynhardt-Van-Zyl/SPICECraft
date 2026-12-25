use crate::{
    circuit::is_ground,
    expression::{affine::uses_parameter, EvalContext, Expr},
    netlist::{ComponentPayload, ModelSpec},
    Result, SpicError,
};
use std::collections::{BTreeMap, HashMap, HashSet};

// Preserve the failing fragment as a slice of the joined card. Strict input
// can map it back to the physical source even for repeated model assignments.
pub(super) type ModelResult<'a> = std::result::Result<ModelSpec, (&'a str, SpicError)>;

pub(super) fn unlocated(_: usize, result: ModelResult<'_>) -> Result<ModelSpec> {
    result.map_err(|(_, error)| error)
}

fn is_junction_geometry(key: &str) -> bool {
    matches!(key, "AD" | "AS" | "PD" | "PS")
}

fn is_mosfet_geometry(key: &str) -> bool {
    matches!(key, "W" | "L" | "M") || is_junction_geometry(key)
}

impl<'a> super::NetlistParser<'a> {
    /// Use the same range checks during parsing and trial replay. Only
    /// MOSFET diffusion areas and perimeters can be explicitly zero.
    pub(crate) fn fet_geometry_value(
        key: &str,
        value: Option<f64>,
    ) -> std::result::Result<f64, &'static str> {
        let value = value.filter(|v| v.is_finite());
        if is_junction_geometry(key) {
            value.filter(|v| *v >= 0.).ok_or("finite and nonnegative")
        } else {
            value.filter(|v| *v > 0.).ok_or("finite and positive")
        }
    }

    pub(crate) fn mosfet_instance(
        name: &str,
        operands: &[&str],
        params: &HashMap<String, f64>,
    ) -> Result<HashMap<String, f64>> {
        let mut values = HashMap::new();
        mosfet_options(name, operands, |key, operand| {
            let value = if is_mosfet_geometry(key) {
                fet_scalar("MOSFET", name, key, operand, params)?
            } else if operand.is_empty() {
                return Ok(());
            } else {
                // Preserve the legacy metadata for unused instance options.
                Self::eval_param_value(operand, params)
            };
            values.insert(key.to_owned(), value);
            Ok(())
        })?;
        Ok(values)
    }

    /// The words on a MOSFET card that are not part of its geometry, with
    /// their offsets in the operands.
    pub(super) fn unsupported_mosfet_options(
        name: &str,
        operands: &str,
    ) -> Result<Vec<(usize, String)>> {
        let mut unsupported = Vec::new();
        located_mosfet_options(name, operands, |offset, key, (start, value)| {
            // `L=1u thermal` has a word behind its value.
            let extra = || {
                Self::constant_expression(value).err()?;
                let words = super::lines::split_operands(value, false).ok()?;
                let word = *words.get(1)?;
                let offset = start + value.substr_range(word)?.start;
                Some((offset, word.to_ascii_uppercase()))
            };
            let found = if is_mosfet_geometry(key) {
                extra()
            } else {
                Some((offset, key.to_owned()))
            };
            unsupported.extend(found);
            Ok(())
        })?;
        Ok(unsupported)
    }

    /// Sweeps require every instance operand to have a known binding.
    pub(crate) fn mosfet_geometry(
        name: &str,
        operands: &[&str],
    ) -> Result<BTreeMap<String, String>> {
        let mut geometry = BTreeMap::new();
        mosfet_options(name, operands, |key, operand| {
            if !is_mosfet_geometry(key) {
                return Err(SpicError::Parse(format!(
                    "unsupported MOSFET option '{key}' for '{name}' in parameter sweep"
                )));
            }
            // Only the final assignment contributes dependencies, as in the nominal map.
            geometry.insert(key.to_owned(), operand.to_owned());
            Ok(())
        })?;
        Ok(geometry)
    }

    pub(crate) fn jfet_operands(
        name: &str,
        operands: &[&str],
    ) -> Result<(Option<String>, Option<String>, Option<String>)> {
        // The model follows the three J pins. Older decks can include an
        // extra ground placeholder before the model, e.g. J1 d g 0 0 NJFET.
        let operands = match operands {
            [ground, model, ..] if is_ground(ground) && !model.contains('=') => &operands[1..],
            _ => operands,
        };
        let Some((model, options)) = operands.split_first() else {
            return Ok((None, None, None));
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
        Ok((
            Some(model),
            area.map(str::to_owned),
            multiplier.map(str::to_owned),
        ))
    }

    pub(crate) fn jfet_instance(
        name: &str,
        operands: &[&str],
        params: &HashMap<String, f64>,
    ) -> Result<ComponentPayload> {
        let (model, area, multiplier) = Self::jfet_operands(name, operands)?;
        let Some(model) = model else {
            return Ok(ComponentPayload::Jfet { model: None });
        };
        let positive = |key: &str, operand: Option<String>| -> Result<f64> {
            let Some(operand) = operand else {
                return Ok(1.0);
            };
            fet_scalar("JFET", name, key, &operand, params)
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

    pub(super) fn parse_models<'line>(
        // Each card, true for one in a definition.
        lines: impl ExactSizeIterator<Item = (&'line str, bool)>,
        context: &EvalContext,
        // Names that a definition declares. Each instance binds the values
        // of its local models that use them, so leave those out here.
        declared: &HashSet<String>,
        mut review: impl FnMut(usize, ModelResult<'_>) -> Result<ModelSpec>,
    ) -> Result<Vec<ModelSpec>> {
        if lines.len() == 0 {
            return Ok(Vec::new());
        }
        lines
            .map(|(line, local)| {
                let (name, kind, mut rest) = model_fields(line).map_err(|e| (line, e))?;
                let parameters = model_parameters(name, kind, &mut rest, |e| {
                    if local && uses_parameter(&e, declared) {
                        return Ok(None);
                    }
                    e.evaluate_constant(context).map(Some)
                })
                .map_err(|e| (rest, e))?
                .into_iter()
                .filter_map(|(key, value)| Some((key, value?)))
                .collect();
                Ok(ModelSpec {
                    name: name.to_string(),
                    kind: kind.to_string(),
                    parameters,
                    source_line: line.to_string(),
                })
            })
            .enumerate()
            .map(|(index, model)| review(index, model))
            .collect()
    }

    /// Bind the same final assignments as the nominal model, retaining
    /// their expressions for reevaluation at each parameter sweep point.
    pub(crate) fn model_expressions(
        line: &str,
        context: &EvalContext,
    ) -> Result<HashMap<String, Expr>> {
        let (name, kind, mut rest) = model_fields(line)?;
        model_parameters(name, kind, &mut rest, |expression| {
            expression.evaluate_constant(context)?;
            Ok(expression)
        })
    }

    /// Keep only the assignments that refer to a parameter.
    pub(crate) fn parameterized_model(line: &str) -> Result<Vec<(String, Expr)>> {
        let (name, kind, mut rest) = model_fields(line)?;
        let constant = EvalContext::default();
        let mut expressions: Vec<_> = model_parameters(name, kind, &mut rest, Ok)?
            .into_iter()
            .filter(|(_, expression)| expression.evaluate_constant(&constant).is_err())
            .collect();
        expressions.sort_by(|(a, _), (b, _)| a.cmp(b));
        Ok(expressions)
    }
}

fn fet_scalar(
    device: &str,
    name: &str,
    key: &str,
    operand: &str,
    params: &HashMap<String, f64>,
) -> Result<f64> {
    let value = super::NetlistParser::scalar_value(operand, params).ok();
    super::NetlistParser::fet_geometry_value(key, value).map_err(|range| {
        SpicError::Parse(format!(
            "invalid {device} {key}='{operand}' for '{name}', expected a {range} scalar"
        ))
    })
}

// Group geometry expressions across spaces, commas and continuation lines.
// A standalone OFF flag can precede or follow the geometry assignments.
fn mosfet_options(
    name: &str,
    operands: &[&str],
    mut visit: impl FnMut(&str, &str) -> Result<()>,
) -> Result<()> {
    located_mosfet_options(name, &operands.join(" "), |_, key, (_, value)| {
        visit(key, value)
    })
}

/// Visit the offset and name of each option, and the offset and text of its
/// value. The offsets are bytes of `operands`.
fn located_mosfet_options(
    name: &str,
    operands: &str,
    mut visit: impl FnMut(usize, &str, (usize, &str)) -> Result<()>,
) -> Result<()> {
    let mut text = std::borrow::Cow::Borrowed(operands);
    if text.contains(['(', ')']) {
        // Both (W=... L=...) and W=... (L=...) occur in legacy decks.
        // Keep parentheses belonging to scalar arithmetic and functions.
        let groups = super::lines::split_operands(operands, true)
            .map_err(|error| SpicError::Parse(format!("MOSFET '{name}': {error}")))?;
        // Write spaces for what goes, so that every offset stays the same.
        let mut spaced = String::with_capacity(operands.len());
        for mut group in groups {
            if let Some(inner) = group.strip_prefix('(').and_then(|s| s.strip_suffix(')')) {
                if inner.contains('=') {
                    group = inner;
                }
            }
            let start = operands.substr_range(group).map_or(0, |range| range.start);
            spaced.extend(std::iter::repeat_n(' ', start - spaced.len()));
            spaced.push_str(group);
        }
        text = spaced.into();
    }
    let at = |part: &str| text.substr_range(part).map_or(0, |range| range.start);
    let (prefix, mut rest) = super::values::split_assignment_operand(&text);
    for flag in prefix.split_whitespace() {
        visit(at(flag), &flag.to_ascii_uppercase(), (0, ""))?;
    }
    while !rest.is_empty() {
        let (key, value, next) = super::values::split_assignment(rest).ok_or_else(|| {
            SpicError::Parse(format!("malformed MOSFET options '{rest}' for '{name}'"))
        })?;
        let start = at(key);
        let key = key.to_ascii_uppercase();
        if let Some((operand, flag)) = value
            .rsplit_once(|ch: char| ch.is_whitespace() || ch == ',')
            .filter(|(operand, tail)| {
                // OFF can also be a parameter, as in W=1u + OFF.
                tail.eq_ignore_ascii_case("OFF")
                    && !operand.trim_end().ends_with(['+', '-', '*', '/', '^'])
            })
        {
            let operand = operand.trim_end_matches(',').trim_end();
            visit(start, &key, (at(operand), operand))?;
            visit(at(flag), "OFF", (0, ""))?;
        } else {
            visit(start, &key, (at(value), value))?;
        }
        rest = next;
    }
    Ok(())
}

fn model_fields(line: &str) -> Result<(&str, &str, &str)> {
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

    Ok((name, kind, assignments))
}

/// Second name of a bipolar parameter in ngspice. C2 and C4 set the same
/// leakage as ISE and ISC, but relative to IS.
fn bipolar_synonym(name: &str) -> Option<&'static str> {
    const PAIRS: [(&str, &str); 9] = [
        ("VAF", "VA"),
        ("VAR", "VB"),
        ("IKF", "IK"),
        ("VJE", "PE"),
        ("VJC", "PC"),
        ("MJE", "ME"),
        ("MJC", "MC"),
        ("ISE", "C2"),
        ("ISC", "C4"),
    ];
    PAIRS.into_iter().find_map(|(first, second)| {
        if name == first {
            Some(second)
        } else {
            (name == second).then_some(first)
        }
    })
}

fn model_parameters<T>(
    name: &str,
    kind: &str,
    assignments: &mut &str,
    retain: impl Fn(Expr) -> std::result::Result<T, String>,
) -> Result<HashMap<String, T>> {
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

        let invalid = |error| {
            SpicError::Parse(format!(
                ".MODEL '{name}' parameter {key}='{operand}': {error}"
            ))
        };
        let expression = super::NetlistParser::constant_expression(operand).map_err(invalid)?;
        let value = retain(expression).map_err(invalid)?;
        let key = key.to_uppercase();
        // Resolve aliases while assignment order is available. Keep the
        // final authored spelling in the typed map.
        let other = match key.as_str() {
            name if bjt => bipolar_synonym(name),
            "TC" if resistor => Some("TC1"),
            "TC1" if resistor => Some("TC"),
            _ => None,
        };
        if let Some(other) = other {
            parameters.remove(other);
        }
        parameters.insert(key, value);
        *assignments = remaining;
    }

    Ok(parameters)
}
