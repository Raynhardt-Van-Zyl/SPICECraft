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
        VoltageControlledVoltageSource
        | VoltageControlledCurrentSource
        | VoltageControlledSwitch
            if NetlistParser::is_polynomial(fields) || expression_control(fields).is_some() =>
        {
            2
        }
        // Without this, `(POLY(1) VS)` names an unknown sense source.
        CurrentControlledCurrentSource | CurrentControlledVoltageSource
            if fields.get(3).is_some_and(|field| field.starts_with('(')) =>
        {
            3
        }
        VoltageControlledSwitch => 4,
        // The substrate is optional. The last field is the model.
        Bjt if fields.len() < 6 => 3,
        // The last field before any parameters names the definition.
        SubcircuitInstance => NetlistParser::port_count(&fields[1..]).saturating_sub(1),
        kind => kind.pin_count_hint(),
    }
}

/// Return the control of an E, G or S card that is an expression instead of
/// two nodes, for example `VALUE={V(a,b)}`, `vol='V(a,b)'`, `LAPLACE {V(a)}`
/// or `TABLE V(a,b) = (0,0)`. Refuse it only where the card is used, since
/// libraries often contain such cards in definitions that a deck never calls.
pub(crate) fn expression_control<'a>(fields: &[&'a str]) -> Option<&'a str> {
    use ComponentKind::*;
    let is_expression = |field: &str| {
        field.starts_with(['{', '\'']) || field.contains('=') && !field.starts_with('(')
    };
    let kind = ComponentKind::from_designator(fields.first()?);
    if !matches!(
        kind,
        VoltageControlledVoltageSource | VoltageControlledCurrentSource | VoltageControlledSwitch
    ) {
        return None;
    }
    let controls = fields.get(3..)?;
    let first = *controls.first()?;
    if is_expression(first) {
        return Some(first);
    }
    if is_grouped(first) {
        return None;
    }
    // `TABLE V(a, b) = (0,0)`, but not the comparison in `{if(k == 1, 5, 2)}`.
    let is_equals = |field: &str| field.starts_with('=') && !field.starts_with("==");
    let mut rest = controls.iter().skip(1).copied();
    let second = rest.clone().next().filter(|field| is_expression(field));
    second.or_else(|| rest.any(is_equals).then_some(first))
}

pub(crate) fn expression_message(owner: &str, control: &str) -> String {
    format!("unsupported expression '{control}' on '{owner}', use a linear B source")
}

impl NetlistParser<'_> {
    /// Number of fields before the parameters of a `.SUBCKT` or X card.
    pub(crate) fn port_count(fields: &[impl AsRef<str>]) -> usize {
        match fields.iter().position(|field| is_parameter(field.as_ref())) {
            // In `r = 1k` the name is a field of its own.
            Some(index) if fields[index].as_ref().starts_with('=') => index.saturating_sub(1),
            Some(index) => index,
            None => fields.len(),
        }
    }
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
fn grouped_node<'a>(fields: &[&'a str]) -> Option<&'a str> {
    let nodes = fields.get(1..)?.iter().take(node_count(fields));
    nodes.copied().find(|field| is_grouped(field))
}

/// Return the first grouped port, given the fields after the definition name.
pub(super) fn grouped_port<'a>(ports: &[&'a str]) -> Option<&'a str> {
    let ports = &ports[..NetlistParser::port_count(ports)];
    ports.iter().copied().find(|field| is_grouped(field))
}

/// Find the first field of a device card that cannot be a node. `used` is
/// false for a card that may belong to a definition without calls.
pub(super) fn refused<'a>(fields: &[&'a str], used: bool) -> Option<(&'a str, String)> {
    if let Some(node) = grouped_node(fields) {
        return Some((node, grouping_message(fields[0], node)));
    }
    let control = expression_control(fields).filter(|_| used)?;
    Some((control, expression_message(fields[0], control)))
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
