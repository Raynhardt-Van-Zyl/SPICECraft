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
                        if !phase.eq_ignore_ascii_case("DC") && !is_waveform(phase) {
                            spec.ac_phase = source_value(phase, params)?;
                            i += 1;
                        }
                    }
                }
                _ if is_waveform(&upper) && spec.waveform.is_none() => {
                    let end = parts[i..]
                        .iter()
                        .position(|part| part.ends_with(')'))
                        .map(|n| i + n + 1)
                        .ok_or_else(|| SpicError::Parse("unterminated source waveform".into()))?;
                    let wave = Self::parse_source_waveform(&parts[i..end], params)?;
                    if !saw_dc {
                        spec.dc_value = match &wave {
                            SourceWaveform::Sin { offset, .. } => *offset,
                            SourceWaveform::Pulse { initial, .. } => *initial,
                            SourceWaveform::Pwl { .. } => wave.value_at(0.0),
                        };
                    }
                    spec.waveform = Some(wave);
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

        Ok(spec)
    }

    pub(crate) fn parse_passive_value(parts: &[&str], params: &HashMap<String, f64>) -> f64 {
        Self::eval_param_value(Self::passive_value_token(parts, params), params)
    }

    pub(crate) fn passive_value_token<'token>(
        parts: &[&'token str],
        params: &HashMap<String, f64>,
    ) -> &'token str {
        if parts.len() > 4 && Self::eval_param_value(parts[3], params) == 0.0 {
            parts[parts.len() - 1]
        } else {
            parts[3]
        }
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
    if let Some(value) = crate::netlist::ParameterStep::literal_value(token) {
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
