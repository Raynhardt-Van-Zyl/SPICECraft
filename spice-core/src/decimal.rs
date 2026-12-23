//! Shared SPICE decimal syntax. Apply the engineering suffix to the decimal
//! exponent before converting to f64, so literals round exactly once.
use num_bigint::BigUint;
use std::borrow::Cow;

pub(crate) const MAX_LITERAL_BYTES: usize = 1024;

/// Split the signed decimal mantissa from its exponent and optional unit suffix.
/// Preserve the mantissa text for exact integer arithmetic in parameter grids.
/// A mil is 254e-7 m, which changes the digits too.
pub(crate) fn split_literal(input: &str) -> Option<(Cow<'_, str>, i32)> {
    if input.len() > MAX_LITERAL_BYTES {
        return None;
    }
    let input = input.trim();
    let unsigned = input.strip_prefix(['+', '-']).unwrap_or(input);
    let mantissa_end = input.len() - unsigned.len()
        + unsigned
            .bytes()
            .take_while(|b| b.is_ascii_digit() || *b == b'.')
            .count();
    let (mantissa, tail) = input.split_at(mantissa_end);
    let (exponent, suffix) = exponent_and_suffix(tail)?;
    if !suffix.bytes().all(|byte| byte.is_ascii_alphabetic()) {
        return None;
    }
    if is_mil(suffix) {
        let (mantissa, scale) = mils(mantissa)?;
        return Some((mantissa.into(), exponent.checked_add(scale)?));
    }
    Some((
        mantissa.into(),
        exponent.checked_add(scale_exponent(suffix))?,
    ))
}

fn is_mil(suffix: &str) -> bool {
    let head = suffix.as_bytes().get(..3);
    head.is_some_and(|head| head.eq_ignore_ascii_case(b"mil"))
}

fn mils(mantissa: &str) -> Option<(String, i32)> {
    let digits = mantissa.trim_start_matches(['+', '-']);
    let sign = if mantissa.starts_with('-') { "-" } else { "" };
    let (integer, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    // The bytes are ASCII and the literal is short.
    let coefficient = format!("{integer}{fraction}").parse::<BigUint>().ok()? * 254u32;
    Some((format!("{sign}{coefficient}"), -7 - fraction.len() as i32))
}

fn exponent_and_suffix(tail: &str) -> Option<(i32, &str)> {
    let Some(after_marker) = tail.strip_prefix(['e', 'E']) else {
        return Some((0, tail));
    };
    let digits = after_marker
        .strip_prefix(['+', '-'])
        .unwrap_or(after_marker);
    let end =
        after_marker.len() - digits.len() + digits.bytes().take_while(u8::is_ascii_digit).count();
    let (exponent, suffix) = after_marker.split_at(end);
    Some((exponent.parse().ok()?, suffix))
}

/// Find a number with the suffix `a` in part of a card. ngspice reads atto,
/// but most authors mean amperes. Skip node and source names in `V(1a)` and
/// the name in `1a=2`.
pub(crate) fn atto_literal(text: &str) -> Option<&str> {
    let in_word = |c: char| c.is_alphanumeric() || "_.$#:[]".contains(c);
    let mut rest = text;
    while let Some(start) = rest.find(in_word) {
        rest = &rest[start..];
        let end = literal_end(rest);
        let word = end
            + rest[end..]
                .find(|c| !in_word(c))
                .unwrap_or(rest.len() - end);
        let suffix = rest[..end].trim_start_matches(|c: char| !c.is_ascii_alphabetic());
        let suffix = match suffix.strip_prefix(['e', 'E']) {
            // The marker of an exponent, unless no digits follow.
            Some(tail) if tail.starts_with(|c: char| "+-0123456789".contains(c)) => {
                tail.trim_start_matches(|c: char| !c.is_ascii_alphabetic())
            }
            _ => suffix,
        };
        let next = rest[word..].trim_start();
        let is_name = next.starts_with('=') && !next.starts_with("==");
        if end == word && end > 0 && suffix.starts_with(['a', 'A']) && !is_name {
            return Some(&rest[..end]);
        }
        let name = &rest[..word];
        rest = &rest[word..];
        if is_probe(name) && rest.trim_start().starts_with('(') {
            rest = rest.find(')').map_or("", |close| &rest[close..]);
        }
    }
    None
}

/// Replace the names in probes such as `V(1a,b)` with spaces. All other text
/// keeps its position.
pub(crate) fn hide_probes(text: &str) -> String {
    let mut hidden = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('(') {
        let before = rest[..open].trim_end();
        let word = before
            .rfind(|c: char| !c.is_alphanumeric() && c != '_')
            .map_or(before, |end| {
                before[end..].trim_start_matches(|c: char| !c.is_alphanumeric())
            });
        let (head, tail) = rest.split_at(open + 1);
        hidden.push_str(head);
        rest = tail;
        if is_probe(word) {
            let close = rest.find(')').unwrap_or(rest.len());
            hidden.push_str(&" ".repeat(close));
            rest = &rest[close..];
        }
    }
    hidden + rest
}

fn is_probe(name: &str) -> bool {
    const PARTS: [&str; 7] = ["", "R", "I", "M", "P", "DB", "D"];
    let part = name.strip_prefix(['V', 'v', 'I', 'i']);
    part.is_some_and(|part| PARTS.iter().any(|name| name.eq_ignore_ascii_case(part)))
}

/// Length of the number at the start with its exponent and letters, or zero.
fn literal_end(text: &str) -> usize {
    let run = |from: usize, accept: fn(&u8) -> bool| {
        from + text.as_bytes()[from..]
            .iter()
            .take_while(|b| accept(b))
            .count()
    };
    let mantissa = run(0, |b| b.is_ascii_digit() || *b == b'.');
    if !text[..mantissa].contains(|c: char| c.is_ascii_digit()) {
        return 0;
    }
    let mut end = mantissa;
    if text[mantissa..].starts_with(['e', 'E']) {
        let signed = text[mantissa + 1..].starts_with(['+', '-']);
        let digits = mantissa + 1 + usize::from(signed);
        let exponent = run(digits, u8::is_ascii_digit);
        if exponent > digits {
            end = exponent;
        }
    }
    run(end, u8::is_ascii_alphabetic)
}

fn scale_exponent(suffix: &str) -> i32 {
    // SPICE ignores unit letters that follow the scale suffix.
    let mut letters = suffix.bytes().map(|c| c.to_ascii_lowercase());
    match (letters.next(), letters.next(), letters.next()) {
        (Some(b'm'), Some(b'e'), Some(b'g')) => 6,
        (Some(b't'), _, _) => 12,
        (Some(b'g'), _, _) => 9,
        (Some(b'k'), _, _) => 3,
        (Some(b'm'), _, _) => -3,
        (Some(b'u'), _, _) => -6,
        (Some(b'n'), _, _) => -9,
        (Some(b'p'), _, _) => -12,
        (Some(b'f'), _, _) => -15,
        _ => 0,
    }
}

fn scaled_value(mantissa: &str, exponent: i32) -> Option<f64> {
    if exponent == 0 {
        mantissa.parse().ok()
    } else {
        format!("{mantissa}e{exponent}").parse().ok()
    }
}

/// A finite decimal that does not round a nonzero value to zero.
pub(crate) fn literal_value(input: &str) -> Option<f64> {
    let (mantissa, exponent) = split_literal(input)?;
    let value = scaled_value(&mantissa, exponent)?;
    (value.is_finite() && (value != 0.0 || !mantissa.bytes().any(|b| matches!(b, b'1'..=b'9'))))
        .then_some(value)
}

/// The legacy scalar API allows infinities and zero on underflow.
pub(crate) fn legacy_value(input: &str) -> Option<f64> {
    let (mantissa, exponent) = split_literal(input)?;
    scaled_value(&mantissa, exponent)
}
