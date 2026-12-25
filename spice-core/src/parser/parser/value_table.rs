//! `VALUE` and `TABLE` forms of the E and G cards. Both become the expression
//! of a behavioral source with the name of the card.
use super::{polynomial::is_single_value, NetlistParser};
use crate::{
    expression::{
        parse_behavioral_checked,
        table::{self, Table},
        EvalContext, Expr, MAX_EXPRESSION_DEPTH,
    },
    netlist::ComponentKind,
    SpicError,
};
use std::collections::HashMap;

/// The text to blame and the reason.
pub(super) type Refusal<'t> = (&'t str, String);
type Parsed<'t, T> = std::result::Result<T, Refusal<'t>>;

/// The parts of a card behind its output nodes.
pub(super) struct Form<'t> {
    pub(super) expression: &'t str,
    /// The coordinates of a `TABLE`.
    pub(super) values: Option<Vec<&'t str>>,
}

/// Split the text behind the output nodes at the keyword.
fn keyword(text: &str) -> Option<(&str, &str)> {
    let end = text.find(|c: char| !c.is_ascii_alphabetic());
    let (word, rest) = text.split_at(end.unwrap_or(text.len()));
    ["VALUE", "VOL", "CUR", "TABLE"]
        .iter()
        .any(|keyword| word.eq_ignore_ascii_case(keyword))
        .then_some((word, rest.trim_start()))
}

/// Whether the fields hold `VALUE` or `TABLE` behind two output nodes. A node
/// may have this name too, as in `E1 o 0 value 0 5`.
pub(crate) fn is_value_or_table(fields: &[&str]) -> bool {
    use ComponentKind::*;
    let kind = fields
        .first()
        .map(|name| ComponentKind::from_designator(name));
    if !matches!(
        kind,
        Some(VoltageControlledVoltageSource | VoltageControlledCurrentSource)
    ) {
        return false;
    }
    let Some((word, rest)) = fields.get(3).and_then(|field| keyword(field)) else {
        return false;
    };
    let next = match rest {
        "" => fields.get(4).copied().unwrap_or_default(),
        rest => rest,
    };
    // `TABLE V(a, b) = (0,0)` lacks its braces, which the reader reports.
    let is_equals = |field: &&str| field.starts_with('=') && !field.starts_with("==");
    next.starts_with('=')
        || next.starts_with(['{', '\''])
            && (word.eq_ignore_ascii_case("VALUE") || word.eq_ignore_ascii_case("TABLE"))
        || word.eq_ignore_ascii_case("TABLE")
            && next.starts_with(['V', 'v', 'I', 'i'])
            && next.contains('(')
            && (next.contains('=') || fields[5..].iter().any(is_equals))
}

impl<'t> Form<'t> {
    pub(super) fn read(owner: &str, text: &'t str) -> Parsed<'t, Self> {
        let (word, rest) = keyword(text).ok_or((text, "expected VALUE or TABLE".into()))?;
        let is_current = owner.starts_with(['G', 'g']);
        if word.eq_ignore_ascii_case(if is_current { "VOL" } else { "CUR" }) {
            let other = if is_current { "CUR" } else { "VOL" };
            return Err((word, format!("write VALUE or {other} on this card")));
        }
        let body = rest.strip_prefix('=').unwrap_or(rest).trim_start();
        let is_table = word.eq_ignore_ascii_case("TABLE");
        let (expression, tail) = match group(body)? {
            Some(parts) => parts,
            None if is_table => {
                return Err((word, "write the input of the table in braces".into()));
            }
            None => (body, ""),
        };
        if expression.trim().is_empty() {
            return Err((word, "the expression is missing".into()));
        }
        if is_table {
            let points = tail.strip_prefix('=').unwrap_or(tail);
            let values = coordinates(points)?;
            if values.is_empty() {
                return Err((word, table::TOO_FEW.into()));
            }
            return Ok(Self {
                expression,
                values: Some(values),
            });
        }
        // `{V(a)}+1` goes on behind the brace, unlike `{V(a)} m=2`.
        let goes_on = body.starts_with('{') && tail.starts_with(|c| "+-*/^<>=!&|?".contains(c));
        if !tail.is_empty() && !goes_on {
            return Err((tail, "unexpected text after the expression".into()));
        }
        Ok(Self {
            expression: if goes_on { body } else { expression },
            values: None,
        })
    }

    /// Check every table, also those that the expression calls. A definition
    /// can wait for its caller to give the parameters.
    pub(super) fn check_tables(
        &self,
        params: &HashMap<String, f64>,
        deferred: bool,
    ) -> Parsed<'t, ()> {
        check_calls(self.expression, params, deferred)?;
        match &self.values {
            Some(values) => check_points("TABLE", values, params, deferred, true),
            None => Ok(()),
        }
    }

    pub(super) fn build(&self, params: &HashMap<String, f64>) -> Parsed<'t, Expr> {
        let text = self.expression;
        let refuse = |reason: String| (text, reason);
        let mut expression = parse_behavioral_checked(text)
            .map_err(|limit| refuse(limit.to_string()))?
            .ok_or_else(|| refuse("invalid expression".into()))?;
        self.check_tables(params, false)?;
        if let Some(values) = &self.values {
            let values = values.iter().map(|&value| {
                NetlistParser::constant_expression(value).map_err(|reason| (value, reason))
            });
            let values = values.collect::<Parsed<_>>()?;
            expression = table::call("TABLE", expression, values);
        }
        expression.validate_behavioral(params).map_err(refuse)?;
        Ok(expression)
    }
}

/// Split at the end of an expression in braces or quotes. The quotes go.
fn group(text: &str) -> Parsed<'_, Option<(&str, &str)>> {
    if let Some(quoted) = text.strip_prefix('\'') {
        return match quoted.split_once('\'') {
            Some((expression, tail)) => Ok(Some((expression, tail.trim()))),
            None => Err((text, "missing the closing quote".into())),
        };
    }
    if !text.starts_with('{') {
        return Ok(None);
    }
    let end = closing(text).ok_or((text, "missing '}'".to_string()))?;
    let (expression, tail) = text.split_at(end + 1);
    Ok(Some((expression, tail.trim())))
}

/// Position of the bracket that closes the first one.
fn closing(text: &str) -> Option<usize> {
    let mut depth = 0;
    text.char_indices().find_map(|(index, c)| {
        match c {
            '(' | '{' => depth += 1,
            ')' | '}' => depth -= 1,
            _ => {}
        }
        (depth == 0).then_some(index)
    })
}

/// Read `(0,0) (1,5)`, `0 0 1 5` or `((0,0),(1,5))`. Parentheses hold whole
/// points, since `(0) (0,1) 5` would pair values of different points.
fn coordinates(text: &str) -> Parsed<'_, Vec<&str>> {
    let mut values: Vec<&str> = Vec::new();
    let mut start = None;
    let mut open = Vec::new();
    let mut braces = 0;
    let mut quoted = false;
    // The last separator, to find a comma without a value before it.
    let mut before = '(';
    for (at, c) in text.char_indices().chain([(text.len(), ' ')]) {
        match c {
            _ if at == text.len() => {}
            '\'' => quoted = !quoted,
            '{' if !quoted => braces += 1,
            '}' if !quoted => braces -= 1,
            _ => {}
        }
        if quoted || braces > 0 || !(c.is_whitespace() || matches!(c, '(' | ')' | ',')) {
            start.get_or_insert(at);
            continue;
        }
        if let Some(start) = start.take() {
            let value = &text[start..at];
            if value.contains('=') {
                return Err((value, "unexpected text after the table points".into()));
            }
            values.push(value);
            before = ' ';
        }
        if at == text.len() && before == ',' {
            let comma = text.trim_end().len() - 1;
            return Err((
                &text[comma..=comma],
                "a value of the table is missing after ','".into(),
            ));
        }
        if c.is_whitespace() {
            continue;
        }
        let field = &text[at..=at];
        if matches!(c, ')' | ',') && matches!(before, '(' | ',') {
            return Err((
                field,
                format!("a value of the table is missing before '{c}'"),
            ));
        }
        if matches!(c, '(' | ')') && values.len() % 2 == 1 {
            let reason = "a point of the table needs two values";
            return Err((values[values.len() - 1], reason.into()));
        }
        if c == '(' {
            open.push(field);
        } else if c == ')' && open.pop().is_none() {
            return Err((field, "the table has an unmatched ')'".into()));
        }
        before = c;
    }
    if let Some(start) = start {
        return Err((
            &text[start..],
            "the table lacks a closing quote or '}'".into(),
        ));
    }
    if let Some(field) = open.pop() {
        return Err((field, "the table lacks a closing ')'".into()));
    }
    Ok(values)
}

/// Check the coordinates that have a value now.
fn check_points<'t>(
    name: &str,
    fields: &[&'t str],
    params: &HashMap<String, f64>,
    deferred: bool,
    is_card: bool,
) -> Parsed<'t, ()> {
    let context = EvalContext {
        params: if deferred {
            // The definition can declare a global name again.
            HashMap::new()
        } else {
            params.clone()
        },
        ..EvalContext::default()
    };
    let mut values = Vec::new();
    for &field in fields {
        if is_card && !is_single_value(field) {
            return Err((field, "write this value of the table in braces".into()));
        }
        let value = if is_card {
            NetlistParser::scalar_value(field, &context.params)
                .map_err(|reason| format!("the table cannot use this value: {reason}"))
        } else {
            parse_behavioral_checked(field)
                .map_err(|limit| limit.to_string())
                .and_then(|value| value.ok_or_else(|| "invalid expression".into()))
                .and_then(|value| table::coordinate(&value, &context))
        };
        match value {
            Ok(value) => values.push(value),
            Err(_) if deferred => {}
            Err(reason) => return Err((field, reason)),
        }
    }
    if values.len() < fields.len() {
        // Only the number of values is known. Any increasing ones will do.
        values = (0..fields.len()).map(|index| index as f64).collect();
    }
    match Table::new(name, &values) {
        Ok(_) => Ok(()),
        Err((index, reason)) => Err((fields.get(index).copied().unwrap_or_default(), reason)),
    }
}

/// Check the points of each `table()` and `pwl()` in an expression.
pub(super) fn check_calls<'t>(
    text: &'t str,
    params: &HashMap<String, f64>,
    deferred: bool,
) -> Parsed<'t, ()> {
    // A node can have this name too.
    let hidden = crate::decimal::hide_probes(text);
    let mut from = 0;
    let mut depth = 0;
    while let Some(open) = hidden[from..].find('(').map(|at| from + at) {
        depth = (depth + 1_usize).saturating_sub(hidden[from..open].matches(')').count());
        if depth > MAX_EXPRESSION_DEPTH {
            // The parser refuses it. Do not search every level again.
            return Ok(());
        }
        from = open + 1;
        let before = hidden[..open].trim_end();
        let start = before.rfind(|c: char| !(c.is_alphanumeric() || "_.$[]#'".contains(c)));
        let start = start.map_or(0, |at| {
            at + before[at..].chars().next().map_or(1, char::len_utf8)
        });
        let name = &before[start..];
        if !table::is_table(name) {
            continue;
        }
        // The parser reports a missing bracket.
        let Some(end) = closing(&hidden[open..]) else {
            return Ok(());
        };
        let fields = arguments(&text[open + 1..open + end]);
        let call = &text[start..=open + end];
        check_points(name, &fields[1..], params, deferred, false)
            .map_err(|(field, reason)| (if field.is_empty() { call } else { field }, reason))?;
    }
    Ok(())
}

/// Split at the commas outside brackets.
fn arguments(text: &str) -> Vec<&str> {
    let mut depth = 0;
    let parts = text.split(|c| {
        match c {
            '(' | '{' => depth += 1,
            ')' | '}' => depth -= 1,
            _ => {}
        }
        c == ',' && depth == 0
    });
    parts.map(str::trim).collect()
}

impl NetlistParser<'_> {
    /// Whether the value of an E, F, G or H card is an expression, in a
    /// `POLY`, `VALUE` or `TABLE` form.
    pub(crate) fn has_expression(fields: &[&str]) -> bool {
        is_value_or_table(fields) || Self::is_polynomial(fields)
    }

    /// The output of such a card, true for a current. Return `None` for any
    /// other card.
    pub(crate) fn expression_source(
        fields: &[&str],
        params: &HashMap<String, f64>,
    ) -> Option<crate::Result<(bool, Expr)>> {
        if !is_value_or_table(fields) {
            return Self::polynomial_source(fields, params);
        }
        let name = fields[0];
        let text = fields[3..].join(" ");
        let expression = Form::read(name, &text).and_then(|form| form.build(params));
        Some(match expression {
            Ok(expression) => Ok((name.starts_with(['G', 'g']), expression)),
            Err((field, reason)) => Err(SpicError::Parse(format!(
                "behavioral source '{name}': '{field}': {reason}"
            ))),
        })
    }
}
