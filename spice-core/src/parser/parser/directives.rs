use super::{AcSweep, AnalysisDirective};
use crate::netlist::ParameterStep;
use std::collections::HashMap;

impl<'a> super::NetlistParser<'a> {
    pub(super) fn prepare_parameter_step(
        directives: &[Vec<String>],
    ) -> Result<Option<ParameterStep>, String> {
        if !directives.iter().any(|operands| {
            operands
                .first()
                .is_some_and(|kind| kind.eq_ignore_ascii_case("PARAM"))
        }) {
            return Ok(None);
        }
        let [operands] = directives else {
            return Err("only one .STEP directive is supported for a parameter sweep".into());
        };
        let [_, name, start, stop, increment] = operands.as_slice() else {
            return Err(".STEP PARAM requires a name, start, stop and increment".into());
        };
        let parse = |operand: &str| {
            Self::finite_literal(operand)
                .ok_or_else(|| format!(".STEP PARAM bound '{operand}' must be a finite number"))
        };
        Ok(Some(ParameterStep {
            name: name.clone(),
            start: parse(start)?,
            stop: parse(stop)?,
            increment: parse(increment)?,
        }))
    }

    pub(crate) fn parse_analysis_directive(
        line: &str,
        params: &HashMap<String, f64>,
    ) -> Option<AnalysisDirective> {
        if !line.trim_start().starts_with('.') {
            return None;
        }

        let parts = Self::split_line(line);
        let keyword = parts.first()?.trim_start_matches('.').to_uppercase();

        match keyword.as_str() {
            "OP" => Some(AnalysisDirective::Op),
            "DC" if parts.len() >= 5 => Some(AnalysisDirective::Dc {
                source: parts[1].to_string(),
                start: Self::eval_param_value(parts[2], params),
                stop: Self::eval_param_value(parts[3], params),
                step: Self::eval_param_value(parts[4], params),
            }),
            "AC" if parts.len() >= 5 => {
                let sweep = match parts[1].to_uppercase().as_str() {
                    "LIN" => AcSweep::Linear,
                    "OCT" => AcSweep::Octave,
                    _ => AcSweep::Decade,
                };
                Some(AnalysisDirective::Ac {
                    sweep,
                    points: Self::parse_value(parts[2]) as usize,
                    start: Self::eval_param_value(parts[3], params),
                    stop: Self::eval_param_value(parts[4], params),
                })
            }
            "AC" if parts.len() >= 4 => Some(AnalysisDirective::Ac {
                sweep: AcSweep::Decade,
                points: Self::parse_value(parts[3]) as usize,
                start: Self::eval_param_value(parts[1], params),
                stop: Self::eval_param_value(parts[2], params),
            }),
            "TRAN" | "TRANS" if parts.len() >= 3 => Some(AnalysisDirective::Tran {
                step: Self::eval_param_value(parts[1], params),
                stop: Self::eval_param_value(parts[2], params),
            }),
            "MEASURE" | "MEAS" => Some(AnalysisDirective::Measure(line.to_string())),
            "STEP" => Some(AnalysisDirective::Step(line.to_string())),
            "NOISE" => Some(AnalysisDirective::Noise(line.to_string())),
            "FOUR" => Some(AnalysisDirective::Fourier(line.to_string())),
            "DISTO" => Some(AnalysisDirective::Disto(line.to_string())),
            "SENS" => Some(AnalysisDirective::Sens(line.to_string())),
            "PZ" => Some(AnalysisDirective::Pz(line.to_string())),
            _ => None,
        }
    }

    pub(crate) fn is_analysis_directive(line: &str) -> bool {
        let trimmed = line.trim_start();
        if !trimmed.starts_with('.') {
            return false;
        }

        let keyword = trimmed
            .split_whitespace()
            .next()
            .unwrap_or_default()
            .trim_start_matches('.')
            .to_uppercase();
        matches!(
            keyword.as_str(),
            "OP" | "DC"
                | "AC"
                | "TRAN"
                | "TRANS"
                | "MEASURE"
                | "MEAS"
                | "STEP"
                | "NOISE"
                | "FOUR"
                | "DISTO"
                | "SENS"
                | "PZ"
        )
    }

    pub(crate) fn parse_legacy_ac_source(
        line: &str,
        params: &HashMap<String, f64>,
    ) -> Option<(f64, f64)> {
        let parts = Self::split_line(line);
        if parts.first()?.to_uppercase() != "AC" || parts.len() < 2 {
            return None;
        }

        let magnitude = Self::eval_param_value(parts[1], params);
        let phase = parts
            .get(2)
            .map(|value| Self::eval_param_value(value, params))
            .unwrap_or(0.0);
        Some((magnitude, phase))
    }
}
