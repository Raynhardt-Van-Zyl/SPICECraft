use super::nodes;
use crate::{
    circuit::{
        elements::{BehavioralCurrentSource, BehavioralVoltageSource, VoltageSource},
        Circuit,
    },
    expression::parse_behavioral_expr,
    parser::NetlistParser,
    Result, SpicError,
};
use std::collections::HashMap;

pub(super) fn assemble_behavioral_source(
    parts: &[&str],
    params: &HashMap<String, f64>,
    circuit: &mut Circuit,
    node_map: &mut HashMap<String, usize>,
) -> Result<()> {
    let name = parts[0];
    let node_p = nodes::get_or_create_node(parts[1], node_map, circuit);
    let node_n = nodes::get_or_create_node(parts[2], node_map, circuit);
    let spec = parts[3..].join(" ");
    let upper = spec.to_uppercase();

    if upper.starts_with("DC ") {
        let value = spec
            .split_whitespace()
            .nth(1)
            .map(|value| NetlistParser::eval_param_value(value, params))
            .unwrap_or(0.0);
        circuit.add_element(Box::new(VoltageSource::dc(name, node_p, node_n, value)));
        return Ok(());
    }

    let (is_current, expr_text) = if let Some(expr) = spec.strip_prefix("I=") {
        (true, expr)
    } else if let Some(expr) = spec.strip_prefix("i=") {
        (true, expr)
    } else if let Some(expr) = spec.strip_prefix("V=") {
        (false, expr)
    } else if let Some(expr) = spec.strip_prefix("v=") {
        (false, expr)
    } else {
        (false, spec.as_str())
    };

    let expr_text = expr_text.trim().trim_matches('{').trim_matches('}').trim();
    let expression = parse_behavioral_expr(expr_text).ok_or_else(|| {
        SpicError::Parse(format!(
            "invalid behavioral source expression '{expr_text}'"
        ))
    })?;

    if is_current {
        circuit.add_element(Box::new(
            BehavioralCurrentSource::new(name, node_p, node_n, expression)
                .with_params(params.clone()),
        ));
    } else {
        circuit.add_element(Box::new(
            BehavioralVoltageSource::new(name, node_p, node_n, expression)
                .with_params(params.clone()),
        ));
    }

    Ok(())
}
