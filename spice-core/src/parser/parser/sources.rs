use super::types::SourceSpec;
use crate::circuit::elements::SourceWaveform;
use crate::Result;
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

        if parts.is_empty() {
            return Ok(spec);
        }

        let mut i = 0;
        let mut saw_dc = false;
        while i < parts.len() {
            let upper = parts[i].to_uppercase();
            match upper.as_str() {
                "DC" => {
                    let value = parts.get(i + 1).ok_or_else(|| {
                        crate::SpicError::Parse("DC source is missing a value".into())
                    })?;
                    spec.dc_value = Self::eval_param_value(value, params);
                    saw_dc = true;
                    i += 2;
                }
                "AC" => {
                    let magnitude = parts.get(i + 1).ok_or_else(|| {
                        crate::SpicError::Parse("AC source is missing a magnitude".into())
                    })?;
                    spec.ac_magnitude = Self::eval_param_value(magnitude, params);
                    spec.ac_phase = parts
                        .get(i + 2)
                        .map(|value| Self::eval_param_value(value, params))
                        .unwrap_or(0.0);
                    i += if parts.get(i + 2).is_some() { 3 } else { 2 };
                }
                _ if upper.starts_with("SIN") => {
                    spec.waveform = Self::parse_source_waveform(parts, i, params);
                    spec.dc_value =
                        Self::parse_function_first_value(parts, i, params).unwrap_or(0.0);
                    i = parts.len();
                }
                _ if upper.starts_with("PULSE") => {
                    spec.waveform = Self::parse_source_waveform(parts, i, params);
                    spec.dc_value =
                        Self::parse_function_first_value(parts, i, params).unwrap_or(0.0);
                    i = parts.len();
                }
                _ if upper.starts_with("PWL") => {
                    spec.waveform = Self::parse_source_waveform(parts, i, params);
                    spec.dc_value =
                        Self::parse_function_first_value(parts, i, params).unwrap_or(0.0);
                    i = parts.len();
                }
                _ if upper.starts_with("EXP") => {
                    spec.dc_value =
                        Self::parse_function_first_value(parts, i, params).unwrap_or(0.0);
                    i = parts.len();
                }
                _ if !saw_dc && i == 0 => {
                    spec.dc_value = Self::eval_param_value(parts[i], params);
                    i += 1;
                }
                _ => {
                    return Err(crate::SpicError::Parse(format!(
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

    pub(crate) fn parse_source_waveform(
        parts: &[&str],
        start: usize,
        params: &HashMap<String, f64>,
    ) -> Option<SourceWaveform> {
        let function_name = parts[start]
            .split_once('(')
            .map(|(name, _)| name)
            .unwrap_or(parts[start])
            .to_uppercase();
        let values = Self::parse_function_values(parts, start, params);

        match function_name.as_str() {
            "SIN" if values.len() >= 3 => Some(SourceWaveform::Sin {
                offset: values[0],
                amplitude: values[1],
                frequency: values[2],
                delay: values.get(3).copied().unwrap_or(0.0),
                damping: values.get(4).copied().unwrap_or(0.0),
                phase_deg: values.get(5).copied().unwrap_or(0.0),
            }),
            "PULSE" if values.len() >= 2 => {
                let rise = values.get(3).copied().unwrap_or(0.0);
                Some(SourceWaveform::Pulse {
                    initial: values[0],
                    pulsed: values[1],
                    delay: values.get(2).copied().unwrap_or(0.0),
                    rise,
                    fall: values.get(4).copied().unwrap_or(rise),
                    width: values.get(5).copied().unwrap_or(f64::INFINITY),
                    period: values.get(6).copied().unwrap_or(f64::INFINITY),
                })
            }
            "PWL" if values.len() >= 2 => {
                let mut points: Vec<(f64, f64)> = values
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|&[time, value]| (time, value))
                    .collect();
                points.sort_by(|a, b| a.0.total_cmp(&b.0));
                Some(SourceWaveform::Pwl { points })
            }
            _ => None,
        }
    }

    pub(crate) fn parse_function_first_value(
        parts: &[&str],
        start: usize,
        params: &HashMap<String, f64>,
    ) -> Option<f64> {
        Self::parse_function_values(parts, start, params)
            .first()
            .copied()
    }

    pub(crate) fn parse_function_values(
        parts: &[&str],
        start: usize,
        params: &HashMap<String, f64>,
    ) -> Vec<f64> {
        let joined = parts[start..].join(" ");
        let Some(open) = joined.find('(') else {
            return Vec::new();
        };
        let close = joined.rfind(')').unwrap_or(joined.len());
        let inner = &joined[open + 1..close];
        inner
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|value| !value.is_empty())
            .map(|value| Self::eval_param_value(value, params))
            .collect()
    }
}
