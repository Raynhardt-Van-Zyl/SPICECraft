use super::types::SourceSpec;
use crate::circuit::elements::SourceWaveform;
use crate::{
    expression::{parse_behavioral_expr, EvalContext},
    Result, SpicError,
};
use std::collections::HashMap;

impl<'a> super::NetlistParser<'a> {
    pub(crate) fn parse_independent_source(
        parts: &[&str],
        params: &HashMap<String, f64>,
    ) -> Result<SourceSpec> {
        let mut spec = SourceSpec {
            dc_value: 0.0,
            ac_magnitude: 0.0,
            ac_phase: 0.0,
            disto_f1: None,
            waveform: None,
        };

        let mut i = 0;
        let mut saw_dc = false;
        let mut saw_ac = false;
        while i < parts.len() {
            let upper = parts[i].to_uppercase();
            match upper.as_str() {
                "DC" if !saw_dc => {
                    let value = parts
                        .get(i + 1)
                        .ok_or_else(|| SpicError::Parse("DC source is missing a value".into()))?;
                    spec.dc_value = source_value(value, params)?;
                    saw_dc = true;
                    i += 2;
                }
                "AC" if !saw_ac => {
                    let magnitude = parts.get(i + 1).ok_or_else(|| {
                        SpicError::Parse("AC source is missing a magnitude".into())
                    })?;
                    spec.ac_magnitude = source_value(magnitude, params)?;
                    saw_ac = true;
                    i += 2;
                    if let Some(phase) = parts.get(i) {
                        if !is_source_clause(phase) {
                            spec.ac_phase = source_value(phase, params)?;
                            i += 1;
                        }
                    }
                }
                "DISTOF1" => {
                    if spec.disto_f1.is_some() {
                        return Err(SpicError::Parse("duplicate DISTOF1 excitation".into()));
                    }
                    i += 1;
                    let magnitude = Self::disto_operand(parts, &mut i, "magnitude", params)?;
                    let phase = if parts.get(i).is_some_and(|part| !is_source_clause(part)) {
                        Self::disto_operand(parts, &mut i, "phase", params)?
                    } else {
                        0.0
                    };
                    if parts.get(i).is_some_and(|part| !is_source_clause(part)) {
                        return Err(SpicError::Parse(
                            "DISTOF1 accepts only a magnitude and optional phase".into(),
                        ));
                    }
                    spec.disto_f1 = Some((magnitude, phase));
                }
                "DISTOF2" => {
                    return Err(SpicError::Parse(
                        "DISTOF2 is unsupported in single-tone distortion analysis".into(),
                    ));
                }
                _ if is_waveform(&upper) && spec.waveform.is_none() => {
                    let end = parts[i..]
                        .iter()
                        .position(|part| part.ends_with(')'))
                        .map(|n| i + n + 1)
                        .ok_or_else(|| SpicError::Parse("unterminated source waveform".into()))?;
                    spec.waveform = Some(Self::parse_source_waveform(&parts[i..end], params)?);
                    i = end;
                }
                _ if i == 0 => {
                    spec.dc_value = source_value(parts[i], params)?;
                    saw_dc = true;
                    i += 1;
                }
                _ => {
                    return Err(SpicError::Parse(format!(
                        "unsupported independent source token '{}'",
                        parts[i]
                    )));
                }
            }
        }

        if !saw_dc {
            if let Some(wave) = &spec.waveform {
                spec.dc_value = match wave {
                    SourceWaveform::Pulse { initial, .. } => *initial,
                    SourceWaveform::Sin { .. } | SourceWaveform::Pwl { .. } => wave.value_at(0.0),
                };
                if !spec.dc_value.is_finite() {
                    return Err(SpicError::Parse("non-finite initial source value".into()));
                }
            }
        }
        Ok(spec)
    }

    fn disto_operand(
        parts: &[&str],
        cursor: &mut usize,
        role: &str,
        params: &HashMap<String, f64>,
    ) -> Result<f64> {
        let start = *cursor;
        let Some(first) = parts.get(start).filter(|part| !is_source_clause(part)) else {
            return Err(SpicError::Parse(format!("DISTOF1 is missing a {role}")));
        };
        // A quoted or braced parameter expression can span several fields.
        let closing = match first.chars().next() {
            Some('{') => Some('}'),
            Some('\'') => Some('\''),
            _ => None,
        };
        *cursor += 1;
        if let Some(delimiter) = closing {
            while !parts[*cursor - 1].ends_with(delimiter) {
                if *cursor == parts.len() {
                    return Err(SpicError::Parse(format!("unterminated DISTOF1 {role}")));
                }
                *cursor += 1;
            }
        }
        let operand = parts[start..*cursor].join(" ");
        Self::scalar_value(&operand, params).map_err(|error| {
            SpicError::Parse(format!("invalid DISTOF1 {role} '{operand}': {error}"))
        })
    }

    fn parse_source_waveform(
        parts: &[&str],
        params: &HashMap<String, f64>,
    ) -> Result<SourceWaveform> {
        let joined = parts.join(" ");
        let invalid = || SpicError::Parse(format!("invalid source waveform '{joined}'"));
        let (name, args) = joined.split_once('(').ok_or_else(invalid)?;
        let values = args
            .strip_suffix(')')
            .ok_or_else(invalid)?
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|v| !v.is_empty())
            .map(|v| source_value(v, params))
            .collect::<Result<Vec<_>>>()?;
        match name.trim().to_ascii_uppercase().as_str() {
            "SIN" if (3..=6).contains(&values.len()) => Ok(SourceWaveform::Sin {
                offset: values[0],
                amplitude: values[1],
                frequency: values[2],
                delay: values.get(3).copied().unwrap_or(0.0),
                damping: values.get(4).copied().unwrap_or(0.0),
                phase_deg: values.get(5).copied().unwrap_or(0.0),
            }),
            "PULSE" if (2..=7).contains(&values.len()) => {
                let rise = values.get(3).copied().unwrap_or(0.0);
                Ok(SourceWaveform::Pulse {
                    initial: values[0],
                    pulsed: values[1],
                    delay: values.get(2).copied().unwrap_or(0.0),
                    rise,
                    fall: values.get(4).copied().unwrap_or(rise),
                    width: values.get(5).copied().unwrap_or(f64::INFINITY),
                    period: values.get(6).copied().unwrap_or(f64::INFINITY),
                })
            }
            "PWL" if !values.is_empty() && values.len().is_multiple_of(2) => {
                let mut points: Vec<(f64, f64)> = values
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|&[time, value]| (time, value))
                    .collect();
                points.sort_by(|a, b| a.0.total_cmp(&b.0));
                Ok(SourceWaveform::Pwl { points })
            }
            _ => Err(invalid()),
        }
    }
}

fn is_source_clause(value: &str) -> bool {
    ["DC", "AC", "DISTOF1", "DISTOF2"]
        .iter()
        .any(|key| value.eq_ignore_ascii_case(key))
        || is_waveform(value)
}

fn is_waveform(value: &str) -> bool {
    matches!(
        value
            .split('(')
            .next()
            .unwrap_or_default()
            .to_ascii_uppercase()
            .as_str(),
        "PULSE" | "SIN" | "PWL"
    )
}

fn source_value(token: &str, params: &HashMap<String, f64>) -> Result<f64> {
    // Avoid allocating a copy of the parameter table for every literal PWL sample.
    if let Some(value) = crate::decimal::literal_value(token) {
        return Ok(value);
    }
    parse_behavioral_expr(token)
        .and_then(|expr| {
            expr.evaluate(&EvalContext {
                params: params.clone(),
                ..EvalContext::default()
            })
        })
        .filter(|v| v.is_finite())
        .ok_or_else(|| SpicError::Parse(format!("invalid source value '{token}'")))
}
