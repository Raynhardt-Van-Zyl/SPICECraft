//! Node fields that ngspice splits further. It reads `(a, b)` as two nodes.
//! Fields here end at spaces only, so `(a` would become a node of its own.
use super::NetlistParser;
use crate::{
    circuit::is_ground,
    netlist::{ComponentKind, SubcircuitSpec},
    SpicError,
};

/// Split the grouped nodes of a device card, given its fields. All other
/// fields stay as they are. Return the first field that cannot be read.
pub(super) fn split_card<'a>(fields: &[&'a str]) -> std::result::Result<Vec<&'a str>, &'a str> {
    use ComponentKind::*;
    let Some(&name) = fields.first() else {
        return Ok(Vec::new());
    };
    let kind = ComponentKind::from_designator(name);
    if matches!(kind, Unknown(_)) {
        return Ok(fields.to_vec());
    }
    // In `S1(s,o) (s,0) SX` the name has taken the first nodes.
    if name_length(name) != Some(name.len()) {
        return Err(name);
    }
    let mut reader = Nodes::new(&fields[1..]);
    let mut nodes = vec![name];
    match kind {
        MutualInductor => return Ok(fields.to_vec()),
        SubcircuitInstance => {
            // The last field before any parameters names the definition. Its
            // name may contain a comma, or follow a parenthesis directly.
            let count = NetlistParser::port_count(&fields[1..]);
            let Some(&last) = fields[1..=count].last() else {
                return Ok(fields.to_vec());
            };
            let split = if is_balanced(last) && !last.starts_with('(') {
                0
            } else {
                last.rfind(')').map_or(0, |index| index + 1)
            };
            let (ports, definition) = last.split_at(split);
            let definition = definition.strip_prefix(',').unwrap_or(definition);
            if definition.is_empty() {
                return Err(last);
            }
            let mut operands = fields[1..count].to_vec();
            operands.extend((!ports.is_empty()).then_some(ports));
            nodes.extend(split_ports(&operands)?);
            nodes.push(definition);
            nodes.extend(&fields[count + 1..]);
            return Ok(nodes);
        }
        VoltageControlledVoltageSource
        | VoltageControlledCurrentSource
        | VoltageControlledSwitch => {
            reader.read(2, &mut nodes)?;
            let mut card = nodes.clone();
            card.extend(reader.remaining());
            if NetlistParser::is_polynomial(&card) || expression_control(&card).is_some() {
                return Ok(card);
            }
            reader.read_open(1, &mut nodes)?;
            if reader.open.is_none() {
                // `TABLE (s,0) 5` would read as the nodes TABLE and s.
                reader.finish()?;
                if reader.rest.starts_with('(') {
                    return Err(reader.fields[0]);
                }
            }
            reader.read(1, &mut nodes)?;
        }
        Bjt => {
            // The substrate is optional. The last field is the model.
            reader.read_open(3, &mut nodes)?;
            if reader.open.is_some() && !reader.rest.starts_with(')') {
                reader.read_open(1, &mut nodes)?;
                reader.finish()?;
            } else {
                reader.finish()?;
                if nodes.len() == 4 && reader.remaining().len() > 1 {
                    reader.read(1, &mut nodes)?;
                }
            }
        }
        _ => reader.read(kind.pin_count_hint(), &mut nodes)?,
    }
    nodes.extend(reader.remaining());
    // Without this, `(POLY(1) VS)` names an unknown sense source.
    if matches!(
        ComponentKind::from_designator(name),
        CurrentControlledCurrentSource | CurrentControlledVoltageSource
    ) {
        if let Some(sense) = nodes.get(3).filter(|field| field.starts_with('(')) {
            return Err(sense);
        }
    }
    Ok(nodes)
}

/// Split grouped ports. Every field must be a node.
pub(super) fn split_ports<'a>(fields: &[&'a str]) -> std::result::Result<Vec<&'a str>, &'a str> {
    let mut nodes = Vec::new();
    let mut reader = Nodes::new(fields);
    reader.read(usize::MAX, &mut nodes)?;
    Ok(nodes)
}

/// Read nodes such as `a b`, `(a b)`, `a,b` or `(a) (b)` from fields that end
/// at spaces. Parentheses inside a name must balance, as in `net(1)`.
struct Nodes<'f, 'a> {
    fields: &'f [&'a str],
    /// Unread end of the first field.
    rest: &'a str,
    /// The field that opened the current group.
    open: Option<&'a str>,
    /// Whether a comma may follow, which only separates two nodes.
    after_node: bool,
}

impl<'f, 'a> Nodes<'f, 'a> {
    fn new(fields: &'f [&'a str]) -> Self {
        Self {
            fields,
            rest: fields.first().copied().unwrap_or_default(),
            open: None,
            after_node: false,
        }
    }

    fn remaining(&self) -> Vec<&'a str> {
        let rest = (!self.rest.is_empty()).then_some(self.rest);
        let next = self.fields.get(1..).unwrap_or_default();
        rest.into_iter().chain(next.iter().copied()).collect()
    }

    fn advance(&mut self, length: usize) {
        self.rest = &self.rest[length..];
        if self.rest.is_empty() && !self.fields.is_empty() {
            self.fields = &self.fields[1..];
            self.rest = self.fields.first().copied().unwrap_or_default();
        }
    }

    /// Read up to `count` nodes and the end of their group.
    fn read(&mut self, count: usize, nodes: &mut Vec<&'a str>) -> std::result::Result<(), &'a str> {
        self.read_open(count, nodes)?;
        self.finish()
    }

    /// Read up to `count` nodes. A card with fewer fields ends early, since a
    /// later check reports missing operands.
    fn read_open(
        &mut self,
        count: usize,
        nodes: &mut Vec<&'a str>,
    ) -> std::result::Result<(), &'a str> {
        let mut found = 0;
        while found < count {
            let Some(&field) = self.fields.first() else {
                break;
            };
            match self.rest.chars().next() {
                Some('(') if self.open.is_none() => {
                    self.open = Some(field);
                    self.after_node = false;
                    self.advance(1);
                }
                Some(')' | ',') => self.separator(field)?,
                _ => {
                    let length = name_length(self.rest).ok_or(field)?;
                    let node = &self.rest[..length];
                    if self.open.is_some() && node.contains('=') {
                        return Err(field);
                    }
                    nodes.push(node);
                    self.after_node = true;
                    self.advance(length);
                    found += 1;
                }
            }
        }
        Ok(())
    }

    fn separator(&mut self, field: &'a str) -> std::result::Result<(), &'a str> {
        // This refuses `()`, `(,a)` and `a,,b`.
        if !self.after_node {
            return Err(field);
        }
        if self.rest.starts_with(',') {
            self.after_node = false;
        } else if self.open.take().is_none() {
            return Err(field);
        }
        self.advance(1);
        Ok(())
    }

    /// Read the separators after the last node.
    fn finish(&mut self) -> std::result::Result<(), &'a str> {
        while self.rest.starts_with([')', ',']) {
            self.separator(self.fields[0])?;
        }
        self.open.map_or(Ok(()), Err)
    }
}

/// Length of the node name at the start, or `None` for `a(1`, `net(a,1)` or a
/// nested group.
fn name_length(text: &str) -> Option<usize> {
    let mut depth = 0;
    for (index, c) in text.char_indices() {
        match c {
            '(' if index == 0 => return None,
            '(' => depth += 1,
            ')' if depth > 0 => depth -= 1,
            ',' if depth > 0 => return None,
            ')' | ',' => return Some(index),
            _ => {}
        }
    }
    (depth == 0).then_some(text.len())
}

/// Return the model of a D, Q, J or M card if it is joined to other text.
/// Compatibility import gives an unknown model default values, so `0,QX` or
/// `(DX)` must not pass for a name. Refuse it only where the card is used.
pub(crate) fn joined_model<'a>(card: &[&'a str]) -> Option<&'a str> {
    use ComponentKind::*;
    let kind = ComponentKind::from_designator(card.first()?);
    let index = match kind {
        Diode | Jfet | Mosfet => 1 + kind.pin_count_hint(),
        // The last field names the model after an optional substrate.
        Bjt => card.len().clamp(5, 6) - 1,
        _ => return None,
    };
    let model = card.get(index)?;
    (model.starts_with('(') || model.contains(',') || !is_balanced(model)).then_some(model)
}

fn is_balanced(field: &str) -> bool {
    let mut depth = 0;
    let closed = field.chars().all(|c| {
        depth += i32::from(c == '(') - i32::from(c == ')');
        depth >= 0
    });
    closed && depth == 0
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
    if !is_balanced(first) || first.starts_with('(') || first.contains(',') {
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

impl NetlistParser<'_> {
    /// Number of nodes, sources and models that a device names before its values.
    pub(super) fn name_count(component: &ComponentKind, fields: &[&str]) -> usize {
        use ComponentKind::*;
        match component {
            // An expression follows the output nodes of an unused definition.
            _ if expression_control(fields).is_some() => 2,
            Jfet if has_area_placeholder(fields) => 5,
            CurrentControlledCurrentSource | CurrentControlledVoltageSource | Diode => 3,
            VoltageControlledVoltageSource
            | VoltageControlledCurrentSource
            | CurrentControlledSwitch
            | Jfet => 4,
            LosslessTransmissionLine | LossyTransmissionLine => 4,
            Mosfet | VoltageControlledSwitch | Bjt => 5,
            SubcircuitInstance => Self::port_count(&fields[1..]),
            _ => 2,
        }
    }

    /// Fields of a card before any comment, with one node in each field. A
    /// card that [`split_card`] refuses stays as written.
    pub(crate) fn split_card_before_comment(line: &str) -> Vec<&str> {
        let fields = Self::split_line_before_comment(line);
        split_card(&fields).unwrap_or(fields)
    }
}

/// `J1 d g s 0 JX` has a zero before the model.
pub(super) fn has_area_placeholder(fields: &[&str]) -> bool {
    fields.get(4).is_some_and(|node| is_ground(node))
        && fields.get(5).is_some_and(|field| !field.contains('='))
}

/// Read the fields of a device card. A failure returns the field to locate
/// and a message. `used` is false for a card that may belong to a definition
/// without calls. ngspice takes the first line of a deck as the title, so a
/// grouped card there is probably no device.
pub(super) fn device_fields<'a>(
    fields: &[&'a str],
    used: bool,
    first_line: bool,
) -> std::result::Result<Vec<&'a str>, (&'a str, String)> {
    let hint = if first_line { TITLE_HINT } else { "" };
    let refuse = |field: &'a str| (field, grouping_message(fields[0], field) + hint);
    let card = split_card(fields).map_err(refuse)?;
    if first_line && card[..] != *fields {
        let grouped = fields.iter().zip(&card).find(|(field, node)| field != node);
        return Err(refuse(grouped.map_or(fields[0], |(field, _)| *field)));
    }
    // A title such as `Diode clamp test (5 V)` is common on the first line.
    if let Some(model) = joined_model(&card).filter(|_| !first_line) {
        return Err(refuse(model));
    }
    match expression_control(&card).filter(|_| used) {
        Some(control) => Err((control, expression_message(fields[0], control) + hint)),
        None => Ok(card),
    }
}

/// Titles such as `Diode clamp (5 V, 1 A)` also read as device cards.
const TITLE_HINT: &str = " (start a title with .TITLE or '*')";

pub(crate) fn grouping_message(owner: &str, field: &str) -> String {
    if name_length(owner) != Some(owner.len()) {
        let end = owner.find(['(', ',', ')']).unwrap_or(owner.len());
        let name = &owner[..end];
        return format!("invalid name '{owner}', write a space after '{name}'");
    }
    format!("invalid field '{field}' on '{owner}', write nodes as 'a b', '(a b)' or 'a,b' and then a space")
}

/// A failure returns the position of the card in the body, or none for the ports.
pub(super) fn check_definition(
    definition: &SubcircuitSpec,
) -> Result<(), (Option<usize>, SpicError)> {
    let name = &definition.name;
    let ports: Vec<&str> = definition
        .external_nodes
        .iter()
        .map(String::as_str)
        .collect();
    // The ports of a parsed definition are split already.
    if let Some(port) = ports
        .iter()
        .find(|port| name_length(port) != Some(port.len()))
    {
        let message = grouping_message(&format!(".SUBCKT {name}"), port);
        return Err((None, SpicError::Parse(message)));
    }
    for (index, card) in definition.body.iter().enumerate() {
        let fields: Vec<&str> = card.fields.iter().map(String::as_str).collect();
        if let Err(node) = split_card(&fields) {
            let message = grouping_message(fields[0], node);
            return Err((Some(index), SpicError::Parse(message)));
        }
    }
    Ok(())
}
