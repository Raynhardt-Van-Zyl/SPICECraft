use super::{AcSweep, AnalysisDirective};
use crate::expression::{parse_behavioral_expr, EvalContext, Expr};
use crate::netlist::ParameterStep;
use crate::SpicError;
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
        ParameterStep::parse_literals(name, start, stop, increment).map(Some)
    }

    pub(crate) fn parse_analysis_directive(
        line: &str,
        params: &HashMap<String, f64>,
    ) -> crate::Result<Option<AnalysisDirective>> {
        if !line.trim_start().starts_with('.') {
            return Ok(None);
        }

        let parts = Self::split_line_before_comment(line);
        let keyword = parts[0].trim_start_matches('.').to_uppercase();

        Ok(match keyword.as_str() {
            "OP" => Some(AnalysisDirective::Op),
            "TF" => Some(parse_transfer_function(&parts)?),
            "DC" => Some(parse_dc_sweep(&parts, params)?),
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
        })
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
                | "TF"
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

fn parse_transfer_function(parts: &[&str]) -> crate::Result<AnalysisDirective> {
    let invalid = || SpicError::Parse(".TF requires V(node) and an independent source name".into());
    let [_, output, source] = parts else {
        return Err(invalid());
    };
    let node = output
        .strip_prefix(['V', 'v'])
        .and_then(|v| v.strip_prefix('('))
        .and_then(|v| v.strip_suffix(')'))
        .filter(|v| !v.is_empty() && !v.contains(['(', ')', ',']))
        .ok_or_else(invalid)?;
    Ok(AnalysisDirective::TransferFunction {
        output_node: node.to_string(),
        input_source: source.to_string(),
    })
}

fn parse_dc_sweep(
    parts: &[&str],
    params: &HashMap<String, f64>,
) -> crate::Result<AnalysisDirective> {
    let [_, source, start, stop, step] = parts else {
        return Err(SpicError::Parse(
            ".DC requires one source, start, stop and step".into(),
        ));
    };

    // Scale suffixes as decimal exponents before rounding to f64. For example,
    // multiplying 3 by 1e-9 would make the third step exceed a 9n stop.
    let operand = |role: &str, token: &str| {
        let invalid = || SpicError::Parse(format!("invalid .DC {role} operand '{token}'"));
        if let Some(value) = ParameterStep::literal_value(token) {
            return Ok(value);
        }
        let expression = parse_behavioral_expr(token).ok_or_else(invalid)?;
        // Do not allow the expression parser to round an unrepresentable
        // decimal literal to zero or bypass the literal size limit.
        if matches!(expression, Expr::Number(_))
            || matches!(&expression, Expr::Neg(arg) if matches!(**arg, Expr::Number(_)))
        {
            // Grouping has already been checked by the expression parser.
            let literal = token.replace(['(', ')', '{', '}'], "");
            return ParameterStep::literal_value(&literal).ok_or_else(invalid);
        }
        expression
            .evaluate(&EvalContext {
                params: params.clone(),
                ..EvalContext::default()
            })
            .filter(|value| value.is_finite())
            .ok_or_else(invalid)
    };
    Ok(AnalysisDirective::Dc {
        source: (*source).to_owned(),
        start: operand("start", start)?,
        stop: operand("stop", stop)?,
        step: operand("step", step)?,
    })
}
