//! Shared SPICE decimal syntax. Apply the engineering suffix to the decimal
//! exponent before converting to f64, so literals round exactly once.

pub(crate) const MAX_LITERAL_BYTES: usize = 1024;

/// Split the signed decimal mantissa from its exponent and optional unit suffix.
/// Preserve the mantissa text for exact integer arithmetic in parameter grids.
pub(crate) fn split_literal(input: &str) -> Option<(&str, i32)> {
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
    Some((mantissa, exponent.checked_add(scale_exponent(suffix))?))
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
    let value = scaled_value(mantissa, exponent)?;
    (value.is_finite() && (value != 0.0 || !mantissa.bytes().any(|b| matches!(b, b'1'..=b'9'))))
        .then_some(value)
}

/// The legacy scalar API allows infinities and zero on underflow.
pub(crate) fn legacy_value(input: &str) -> Option<f64> {
    let (mantissa, exponent) = split_literal(input)?;
    scaled_value(mantissa, exponent)
}
