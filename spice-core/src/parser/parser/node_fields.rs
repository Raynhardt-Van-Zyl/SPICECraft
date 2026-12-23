//! Node fields that ngspice splits further. It reads `(a, b)` as two nodes.
//! Fields here end at spaces only, so `(a` would become a node of its own.
use super::NetlistParser;
use crate::{
    netlist::{ComponentKind, SubcircuitSpec},
    Result, SpicError,
};

/// Number of leading fields that must be nodes. A shorter card returns at
/// most the fields it has, before any check for missing operands.
fn node_count(fields: &[&str]) -> usize {
    use ComponentKind::*;
    match ComponentKind::from_designator(fields[0]) {
        MutualInductor | Unknown(_) => 0,
        VoltageControlledVoltageSource | VoltageControlledCurrentSource
            if NetlistParser::is_polynomial(fields)
                || fields.get(3).is_some_and(|field| is_function(field)) =>
        {
            2
        }
        VoltageControlledSwitch => 4,
        // The substrate is optional. The last field is the model.
        Bjt if fields.len() < 6 => 3,
        // The last field before any parameters names the definition.
        SubcircuitInstance => port_count(&fields[1..]).saturating_sub(1),
        kind => kind.pin_count_hint(),
    }
}

/// `VALUE` and `TABLE` forms have an expression in place of control nodes.
fn is_function(field: &str) -> bool {
    let word = field.split(['=', '{', '(']).next().unwrap_or_default();
    ["VALUE", "TABLE"]
        .iter()
        .any(|form| word.eq_ignore_ascii_case(form))
}

fn port_count(fields: &[&str]) -> usize {
    fields
        .iter()
        .position(|field| is_parameter(field))
        .unwrap_or(fields.len())
}

/// Recognize `PARAMS:` or an assignment on a `.SUBCKT` or X card.
pub(super) fn is_parameter(field: &str) -> bool {
    field.contains('=')
        || field
            .split_once(':')
            .is_some_and(|(key, _)| key.eq_ignore_ascii_case("PARAMS"))
}

/// Names such as `net(1)` and `Net-(D1-Pad1)` are common in exported decks.
fn is_grouped(field: &str) -> bool {
    let mut depth = 0;
    for c in field.chars() {
        depth += i32::from(c == '(') - i32::from(c == ')');
        if depth < 0 {
            return true;
        }
    }
    depth != 0 || field.starts_with('(') || field.contains(',')
}

/// Return the first grouped node field of a device card.
pub(super) fn grouped_node<'a>(fields: &[&'a str]) -> Option<&'a str> {
    let nodes = fields.get(1..)?.iter().take(node_count(fields));
    nodes.copied().find(|field| is_grouped(field))
}

/// Return the first grouped port, given the fields after the definition name.
pub(super) fn grouped_port<'a>(ports: &[&'a str]) -> Option<&'a str> {
    let ports = &ports[..port_count(ports)];
    ports.iter().copied().find(|field| is_grouped(field))
}

/// Titles such as `Diode clamp (5 V, 1 A)` also read as device cards.
pub(super) const TITLE_HINT: &str = " (start a title with .TITLE or '*')";

pub(super) fn grouping_message(owner: &str, field: &str) -> String {
    format!(
        "invalid node '{field}' on '{owner}', separate nodes by spaces \
         without parentheses or commas"
    )
}

pub(super) fn check_definition(definition: &SubcircuitSpec) -> Result<()> {
    let name = &definition.name;
    let ports: Vec<&str> = definition
        .external_nodes
        .iter()
        .map(String::as_str)
        .collect();
    if let Some(port) = grouped_port(&ports) {
        let message = grouping_message(&format!(".SUBCKT {name}"), port);
        return Err(SpicError::Parse(message));
    }
    for card in &definition.body {
        let fields: Vec<&str> = card.fields.iter().map(String::as_str).collect();
        if let Some(node) = grouped_node(&fields) {
            let message = grouping_message(fields[0], node);
            return Err(SpicError::Parse(format!(".SUBCKT {name}: {message}")));
        }
    }
    Ok(())
}
