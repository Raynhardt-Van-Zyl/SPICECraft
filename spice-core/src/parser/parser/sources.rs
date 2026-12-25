use super::{lines::split_operands, types::SourceSpec, NetlistParser};
use crate::circuit::elements::SourceWaveform;
use crate::{Result, SpicError};
use std::collections::HashMap;

impl<'a> NetlistParser<'a> {
    /// Extract the single DC operand for a prepared parameter sweep.
    /// Extra source clauses are unsupported even when their nominal value is zero.
    pub(crate) fn dc_source_operand(parts: &[&str]) -> Option<String> {
        let text = parts.join(" ");
        let fields = split_operands(&text, false).ok()?;
        match fields.as_slice() {
            [value] if !is_source_clause(value) => Some((*value).to_owned()),
            [dc, value] if dc.eq_ignore_ascii_case("DC") => Some((*value).to_owned()),
            _ => None,
        }
    }

    pub(crate) fn parse_independent_source(
        parts: &[&str],
        params: &HashMap<String, f64>,
    ) -> Result<SourceSpec> {
        // Card fields arrive split on whitespace, including spaces inside
        // expressions. Keep each waveform together until parsing its arguments.
        let text = parts.join(" ");
        let fields = split_operands(&text, false).map_err(SpicError::Parse)?;
        let parts = fields.as_slice();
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
            match parts[i] {
                token if token.eq_ignore_ascii_case("DC") && !saw_dc => {
                    let value = parts
                        .get(i + 1)
                        .ok_or_else(|| SpicError::Parse("DC source is missing a value".into()))?;
                    spec.dc_value = source_value(value, params)?;
                    saw_dc = true;
                    i += 2;
                }
                token if token.eq_ignore_ascii_case("AC") && !saw_ac => {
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
                token if token.eq_ignore_ascii_case("DISTOF1") => {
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
                token if token.eq_ignore_ascii_case("DISTOF2") => {
                    return Err(SpicError::Parse(
                        "DISTOF2 is unsupported in single-tone distortion analysis".into(),
                    ));
                }
                token if is_waveform(token) && spec.waveform.is_none() => {
                    // Accept both SIN(...) and SIN (...).
                    let (name, group) = if let Some(open) = token.find('(') {
                        token.split_at(open)
                    } else {
                        i += 1;
                        let group = parts.get(i).ok_or_else(|| {
                            SpicError::Parse(format!("missing arguments for {token}"))
                        })?;
                        (token, *group)
                    };
                    spec.waveform = Some(Self::parse_source_waveform(name, group, params)?);
                    i += 1;
                }
                token if i == 0 => {
                    spec.dc_value = source_value(token, params)?;
                    saw_dc = true;
                    i += 1;
                }
                token => {
                    return Err(unsupported_waveform(token).unwrap_or_else(|| {
                        SpicError::Parse(format!("unsupported independent source token '{token}'"))
                    }));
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
        let Some(operand) = parts.get(*cursor).filter(|part| !is_source_clause(part)) else {
            return Err(SpicError::Parse(format!("DISTOF1 is missing a {role}")));
        };
        *cursor += 1;
        Self::scalar_value(operand, params).map_err(|error| {
            SpicError::Parse(format!("invalid DISTOF1 {role} '{operand}': {error}"))
        })
    }

    /// The first `PWL` time that is before the one that it follows. A time
    /// without a value from `params` is left out. The parser sorts the points.
    /// ngspice 44.2 only warns and keeps them in the order of the card.
    pub(crate) fn decreasing_pwl_time<'s>(
        values: &'s str,
        params: &HashMap<String, f64>,
    ) -> Option<(&'s str, &'s str)> {
        let fields = split_operands(values, false).ok()?;
        let (at, name) = fields.iter().enumerate().find_map(|(at, field)| {
            let name = field.split('(').next()?;
            name.eq_ignore_ascii_case("PWL").then_some((at, name))
        })?;
        // Accept both PWL(...) and PWL (...).
        let mut group = &fields[at][name.len()..];
        if group.is_empty() {
            group = fields.get(at + 1)?;
        }
        let points = split_operands(group.strip_prefix('(')?.strip_suffix(')')?, true).ok()?;
        let mut last: Option<(&str, f64)> = None;
        for time in points.into_iter().step_by(2) {
            let Ok(seconds) = Self::scalar_value(time, params) else {
                continue;
            };
            match last {
                Some((before, latest)) if seconds < latest => return Some((time, before)),
                _ => last = Some((time, seconds)),
            }
        }
        None
    }

    fn parse_source_waveform(
        name: &str,
        group: &str,
        params: &HashMap<String, f64>,
    ) -> Result<SourceWaveform> {
        let invalid = || SpicError::Parse(format!("invalid source waveform '{name}{group}'"));
        let args = group
            .strip_prefix('(')
            .and_then(|args| args.strip_suffix(')'))
            .ok_or_else(invalid)?;
        let values = split_operands(args, true)
            .map_err(SpicError::Parse)?
            .into_iter()
            .map(|operand| source_value(operand, params))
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
    matches!(waveform_name(value).as_str(), "PULSE" | "SIN" | "PWL")
}

fn waveform_name(value: &str) -> String {
    let name = value.split('(').next().unwrap_or_default();
    name.to_ascii_uppercase()
}

/// The other waveforms that ngspice 44.2 reads.
fn unsupported_waveform(value: &str) -> Option<SpicError> {
    let name = waveform_name(value);
    matches!(name.as_str(), "EXP" | "SFFM" | "AM").then(|| {
        SpicError::Parse(format!(
            "unsupported waveform '{name}', use SIN, PULSE or PWL"
        ))
    })
}

fn source_value(token: &str, params: &HashMap<String, f64>) -> Result<f64> {
    NetlistParser::scalar_value(token, params).map_err(|error| {
        // `exp(1)` is a value, while `EXP(0 1 1u)` is none.
        unsupported_waveform(token)
            .unwrap_or_else(|| SpicError::Parse(format!("invalid source value '{token}': {error}")))
    })
}
