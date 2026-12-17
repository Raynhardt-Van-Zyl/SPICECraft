use super::{AcSweep, AnalysisDirective};
use crate::expression::{parse_behavioral_expr, EvalContext, Expr};
use crate::netlist::{DistortionSweep, ParameterStep, VoltageNoiseSweep};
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
            "AC" => Some(parse_ac_sweep(&parts, params)?),
            "TRAN" | "TRANS" => Some(parse_transient(&parts, params)?),
            "IC" => {
                return Err(SpicError::Parse(
                    ".IC node initial conditions are unsupported".into(),
                ))
            }
            "MEASURE" | "MEAS" => Some(AnalysisDirective::Measure(line.to_string())),
            "STEP" => Some(AnalysisDirective::Step(line.to_string())),
            "NOISE" => Some(parse_noise_sweep(&parts, params)?),
            "FOUR" => Some(AnalysisDirective::Fourier(line.to_string())),
            "DISTO" => {
                if parts.len() > 5 {
                    return Err(SpicError::Parse(
                        ".DISTO supports only single-tone sweeps without a frequency ratio".into(),
                    ));
                }
                let (sweep, points, start, stop) =
                    parse_frequency_sweep(".DISTO", &parts[1..], params)?;
                if start == 0.0 || (sweep == AcSweep::Linear && start == stop) {
                    return Err(SpicError::Parse(
                        ".DISTO requires positive frequencies and distinct LIN bounds".into(),
                    ));
                }
                Some(AnalysisDirective::DistoSweep(DistortionSweep {
                    sweep,
                    points,
                    start,
                    stop,
                    reference_signal: None,
                }))
            }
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
    let invalid =
        || SpicError::Parse(".TF requires V(out[,ref]) and an independent source name".into());
    let [_, measurement @ .., source] = parts else {
        return Err(invalid());
    };
    let measurement = measurement.join(" ");
    let Some((positive, negative, "")) = super::NetlistParser::voltage_probe(&measurement) else {
        return Err(invalid());
    };
    let input_source = (*source).to_string();
    Ok(match negative {
        Some(reference) => AnalysisDirective::DifferentialTransfer {
            output_positive: positive.to_string(),
            output_negative: reference.to_string(),
            input_source,
        },
        None => AnalysisDirective::TransferFunction {
            output_node: positive.to_string(),
            input_source,
        },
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

    Ok(AnalysisDirective::Dc {
        source: (*source).to_owned(),
        start: analysis_operand(params, ".DC", "start", start)?,
        stop: analysis_operand(params, ".DC", "stop", stop)?,
        step: analysis_operand(params, ".DC", "step", step)?,
    })
}

fn analysis_operand(
    params: &HashMap<String, f64>,
    directive: &str,
    role: &str,
    token: &str,
) -> crate::Result<f64> {
    // Scale suffixes as decimal exponents before rounding to f64. For example,
    // multiplying 3 by 1e-9 would make the third step exceed a 9n stop.
    let invalid = || SpicError::Parse(format!("invalid {directive} {role} operand '{token}'"));
    if let Some(value) = crate::decimal::literal_value(token) {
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
        return crate::decimal::literal_value(&literal).ok_or_else(invalid);
    }
    expression
        .evaluate(&EvalContext {
            params: params.clone(),
            ..EvalContext::default()
        })
        .filter(|value| value.is_finite())
        .ok_or_else(invalid)
}

fn parse_ac_sweep(
    parts: &[&str],
    params: &HashMap<String, f64>,
) -> crate::Result<AnalysisDirective> {
    let (sweep, points, start, stop) = parse_frequency_sweep(".AC", &parts[1..], params)?;
    Ok(AnalysisDirective::Ac {
        sweep,
        points,
        start,
        stop,
    })
}

fn parse_noise_sweep(
    parts: &[&str],
    params: &HashMap<String, f64>,
) -> crate::Result<AnalysisDirective> {
    let invalid = || {
        SpicError::Parse(
            ".NOISE requires V(out[,ref]) source {LIN|DEC|OCT} count start stop".into(),
        )
    };
    let [_, measurement @ .., input_source, mode, count, start, stop] = parts else {
        return Err(invalid());
    };
    // Spaces around the comma in a differential voltage are optional.
    let measurement = measurement.join(" ");
    let Some((output, reference, "")) = super::NetlistParser::voltage_probe(&measurement) else {
        return Err(invalid());
    };
    let reference = reference.unwrap_or("0");
    let (sweep, points, start, stop) =
        parse_frequency_sweep(".NOISE", &[mode, count, start, stop], params)?;
    Ok(AnalysisDirective::NoiseSweep(VoltageNoiseSweep {
        output_node: output.to_owned(),
        ref_node: reference.to_owned(),
        input_source: (*input_source).to_owned(),
        sweep,
        points,
        start,
        stop,
    }))
}

fn parse_frequency_sweep(
    directive: &str,
    parts: &[&str],
    params: &HashMap<String, f64>,
) -> crate::Result<(AcSweep, usize, f64, f64)> {
    let invalid = || {
        SpicError::Parse(format!(
            "{directive} requires LIN, DEC or OCT, a point count, start and stop"
        ))
    };
    let mode = |value: &str| match value.to_ascii_uppercase().as_str() {
        "LIN" => Some(AcSweep::Linear),
        "DEC" => Some(AcSweep::Decade),
        "OCT" => Some(AcSweep::Octave),
        _ => None,
    };
    let (sweep, points, start, stop) = match parts {
        [kind, points, start, stop] => (mode(kind).ok_or_else(invalid)?, points, start, stop),
        [start, stop, points] if directive == ".AC" && mode(start).is_none() => {
            (AcSweep::Logarithmic, points, start, stop)
        }
        _ => return Err(invalid()),
    };
    let points = analysis_operand(params, directive, "count", points)?;
    if points < 1.0 || points.fract() != 0.0 || points >= usize::MAX as f64 {
        return Err(SpicError::Parse(format!(
            "{directive} requires a positive integer point count"
        )));
    }
    let start = analysis_operand(params, directive, "start", start)?;
    let stop = analysis_operand(params, directive, "stop", stop)?;
    if start < 0.0 || stop < start || (sweep != AcSweep::Linear && start == 0.0) {
        return Err(SpicError::Parse(format!(
            "invalid {directive} frequency bounds"
        )));
    }
    Ok((sweep, points as usize, start, stop))
}

fn parse_transient(
    parts: &[&str],
    params: &HashMap<String, f64>,
) -> crate::Result<AnalysisDirective> {
    let (operands, uic) = match parts.split_last() {
        Some((flag, rest)) if flag.eq_ignore_ascii_case("UIC") => (rest, true),
        _ => (parts, false),
    };
    if operands.iter().any(|arg| arg.eq_ignore_ascii_case("UIC")) {
        return Err(SpicError::Parse(
            ".TRAN accepts UIC only once as the final argument".into(),
        ));
    }
    let [_, step, stop, window @ ..] = operands else {
        return Err(SpicError::Parse(
            ".TRAN requires a time step and stop time".into(),
        ));
    };
    if window.len() > 2 {
        return Err(SpicError::Parse(
            ".TRAN expects TSTEP TSTOP [TSTART [TMAX]] [UIC]".into(),
        ));
    }
    let step = analysis_operand(params, ".TRAN", "step", step)?;
    let stop = analysis_operand(params, ".TRAN", "stop", stop)?;
    if step <= 0.0 || stop <= 0.0 {
        return Err(SpicError::Parse(
            ".TRAN step and stop time must be positive".into(),
        ));
    }
    if window.is_empty() && !uic {
        return Ok(AnalysisDirective::Tran { step, stop });
    }
    let start = window
        .first()
        .map(|token| analysis_operand(params, ".TRAN", "start", token))
        .transpose()?
        .unwrap_or(0.0);
    let max_step = window
        .get(1)
        .map(|token| analysis_operand(params, ".TRAN", "maximum step", token))
        .transpose()?;
    if start < 0.0 || start >= stop {
        return Err(SpicError::Parse(
            ".TRAN requires 0 <= TSTART < TSTOP".into(),
        ));
    }
    if max_step.is_some_and(|dt| dt <= 0.0) {
        return Err(SpicError::Parse(".TRAN TMAX must be positive".into()));
    }
    Ok(if uic {
        AnalysisDirective::TranUic {
            step,
            stop,
            start,
            max_step,
        }
    } else {
        AnalysisDirective::TranWindow {
            step,
            stop,
            start,
            max_step,
        }
    })
}
