use super::{AnalysisKind, Crossing, Edge, MeasureType, Measurement, TimingEvent, WindowStatistic};
use crate::{
    decimal::literal_value,
    expression::{
        affine::{uses_circuit_references, uses_time},
        Expr,
    },
    parser::NetlistParser,
    Result, SpicError,
};

impl Measurement {
    /// Decode one .MEAS or .MEASURE request. Node and scalar lookup happen
    /// during evaluation, so the names keep their original spelling.
    pub fn from_directive(line: &str) -> Result<Self> {
        let line = line.trim();
        if line.contains(['\r', '\n']) {
            return Err(invalid("expected one directive per line"));
        }
        let parts = NetlistParser::split_line_before_comment(line);
        let [keyword, analysis, name, operation, tail @ ..] = parts.as_slice() else {
            return Err(invalid("expected analysis, name and measurement operation"));
        };
        if !keyword.eq_ignore_ascii_case(".MEAS") && !keyword.eq_ignore_ascii_case(".MEASURE") {
            return Err(invalid("expected .MEAS or .MEASURE"));
        }
        let analysis_type = match analysis.to_ascii_uppercase().as_str() {
            "TRAN" => AnalysisKind::Tran,
            "AC" => AnalysisKind::Ac,
            "DC" => AnalysisKind::Dc,
            _ => return Err(invalid("only TRAN, AC and DC are supported")),
        };
        if !valid_name(name) {
            return Err(invalid("invalid measurement name"));
        }
        // PARAM may be followed immediately by '=' or separated by spaces.
        let op = operation.split_once('=').map_or(*operation, |(key, _)| key);
        if op.eq_ignore_ascii_case("PARAM") {
            let assignment = parts[3..].join(" ");
            let expression = assignment[op.len()..]
                .trim_start()
                .strip_prefix('=')
                .ok_or_else(|| invalid("expected PARAM=<scalar expression>"))?
                .trim();
            let measurement = Self::new_param(name, expression, analysis_type);
            measurement
                .parameter_expression()
                .map_err(|reason| invalid(&format!("'{name}' PARAM: {reason}")))?;
            return Ok(measurement);
        }
        let tail = tail.join(" ");
        if operation.eq_ignore_ascii_case("TRIG") {
            if analysis_type != AnalysisKind::Tran {
                return Err(invalid("TRIG and TARG require TRAN"));
            }
            // Only search for the separator after the trigger probe. Its
            // node or branch name could itself be TARG, even with internal spaces.
            let options = if tail.starts_with(['V', 'v', 'I', 'i']) {
                measurement_probe(&tail, analysis_type)?.1
            } else {
                &tail
            };
            let offset = options
                .to_ascii_uppercase()
                .find(" TARG ")
                .ok_or_else(|| invalid("TRIG requires a TARG event"))?;
            let split = tail.len() - options.len() + offset;
            let trigger = timing_event(&tail[..split])?;
            let target = timing_event(&tail[split + " TARG ".len()..])?;
            return Ok(Self {
                name: (*name).to_string(),
                measure_type: MeasureType::Delay { trigger, target },
                expr: tail,
                analysis_type,
            });
        }
        let (expr, options) = measurement_probe(&tail, analysis_type)?;
        let condition = |probe, options: &str| {
            let event = crossing(probe, options)?;
            if analysis_type != AnalysisKind::Tran && event.delay.is_some() {
                return Err(invalid("TD requires TRAN"));
            }
            Ok(event)
        };
        let operation = operation.to_ascii_uppercase();
        let measure_type = match operation.as_str() {
            "MAX_AT" => statistic(WindowStatistic::MaxAt, options, analysis_type)?,
            "MIN_AT" => statistic(WindowStatistic::MinAt, options, analysis_type)?,
            "MAX" => statistic(WindowStatistic::Max, options, analysis_type)?,
            "MIN" => statistic(WindowStatistic::Min, options, analysis_type)?,
            "PP" => statistic(WindowStatistic::PeakToPeak, options, analysis_type)?,
            "RMS" => statistic(WindowStatistic::Rms, options, analysis_type)?,
            "AVG" => statistic(WindowStatistic::Average, options, analysis_type)?,
            "INTEG" => statistic(WindowStatistic::Integral, options, analysis_type)?,
            "WHEN" => MeasureType::When {
                condition: condition(expr.clone(), options)?,
                find: None,
            },
            "FIND" => {
                let when = options
                    .strip_prefix(' ')
                    .and_then(|s| s.split_once(' '))
                    .filter(|(keyword, _)| keyword.eq_ignore_ascii_case("WHEN"));
                if let Some((_, tail)) = when {
                    let (probe, options) = measurement_probe(tail, analysis_type)?;
                    MeasureType::When {
                        condition: condition(probe, options)?,
                        find: Some(expr.clone()),
                    }
                } else {
                    MeasureType::FindAt {
                        expr: expr.clone(),
                        at: find_at(options, analysis_type)?,
                    }
                }
            }
            _ => {
                return Err(invalid(&format!(
                    "unsupported {analysis} operation '{operation}'"
                )))
            }
        };
        Ok(Self {
            name: (*name).to_owned(),
            measure_type,
            expr,
            analysis_type,
        })
    }

    // Typed requests also pass through here. Names cannot be resolved until
    // earlier requests have completed, but live circuit probes are never valid.
    pub(super) fn parameter_expression(&self) -> std::result::Result<Expr, String> {
        let operand = self.expr.trim();
        let inner = operand
            .strip_prefix('\'')
            .and_then(|v| v.strip_suffix('\''))
            .unwrap_or(operand);
        if inner.contains('\'') {
            return Err("single quotes must enclose the entire expression".into());
        }
        let expr = NetlistParser::constant_expression(inner.trim())?;
        if uses_time(&expr) || uses_circuit_references(&expr) {
            return Err("scalar expressions cannot use time or circuit probes".into());
        }
        Ok(expr)
    }
}

fn invalid(message: &str) -> SpicError {
    SpicError::Parse(format!(".MEAS: {message}"))
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && !name.contains(['(', ')', ',', '=', '{', '}', '\'', '"'])
        && !name.contains(|c: char| c.is_whitespace() || c.is_control())
}

pub(crate) fn voltage_probe(text: &str) -> Result<(String, &str)> {
    let (first, second, tail) = NetlistParser::voltage_probe(text)
        .ok_or_else(|| invalid("expected V(node) or V(positive,negative)"))?;
    let expr = match second {
        Some(second) => format!("V({first},{second})"),
        None => format!("V({first})"),
    };
    Ok((expr, tail))
}

pub(super) fn measurement_probe(text: &str, analysis: AnalysisKind) -> Result<(String, &str)> {
    if analysis != AnalysisKind::Ac {
        if text.starts_with(['I', 'i']) {
            let end = text
                .find(')')
                .ok_or_else(|| invalid("unterminated current probe"))?
                + 1;
            let branch = NetlistParser::current_probe(&text[..end])
                .ok_or_else(|| invalid("expected I(branch)"))?;
            return Ok((format!("I({branch})"), &text[end..]));
        }
        return voltage_probe(text);
    }
    let (function, rest) = text
        .split_once('(')
        .ok_or_else(|| invalid("expected an AC voltage or current probe"))?;
    let function = function.trim_end().to_ascii_uppercase();
    super::Projection::parse(&function)
        .ok_or_else(|| invalid("expected an AC voltage or current projection"))?;
    let (args, tail) = rest
        .split_once(')')
        .ok_or_else(|| invalid("unterminated AC probe"))?;
    if function.starts_with('I') {
        let branch = NetlistParser::current_argument(args)
            .ok_or_else(|| invalid("expected a single branch name for current"))?;
        return Ok((format!("{function}({branch})"), tail));
    }
    // Use the same node validation as V(), without allowing AC projections
    // in other directives or changing the spelling of the node names.
    let (mut probe, _) = voltage_probe(&format!("V({args})"))?;
    probe.replace_range(..1, &function);
    Ok((probe, tail))
}

fn coordinate(literal: &str, analysis: AnalysisKind) -> Result<f64> {
    let value = literal_value(literal)
        .ok_or_else(|| invalid("AT, FROM and TO require finite numeric literals"))?;
    match analysis {
        AnalysisKind::Tran if value < 0.0 => Err(invalid("TRAN times must be nonnegative")),
        AnalysisKind::Ac if value < 0.0 => Err(invalid("AC frequencies must be nonnegative")),
        _ => Ok(value),
    }
}

fn find_at(options: &str, analysis: AnalysisKind) -> Result<f64> {
    let (_, value) = options
        .strip_prefix(' ')
        .and_then(|rest| rest.split_once('='))
        .filter(|(key, _)| key.trim().eq_ignore_ascii_case("AT"))
        .ok_or_else(|| invalid("FIND requires AT=<value> or WHEN"))?;
    coordinate(value.trim(), analysis)
}

fn operand(input: &str) -> (&str, &str) {
    let input = input.trim_start();
    input.split_once(char::is_whitespace).unwrap_or((input, ""))
}

fn statistic(
    statistic: WindowStatistic,
    mut options: &str,
    analysis: AnalysisKind,
) -> Result<MeasureType> {
    if options.is_empty() {
        return Ok(statistic.into());
    }
    if !options.starts_with(' ') {
        return Err(invalid("expected a space before FROM or TO"));
    }
    let mut from = None;
    let mut to = None;
    while !options.is_empty() {
        let (key, tail) = options
            .split_once('=')
            .ok_or_else(|| invalid("expected FROM=<value> or TO=<value>"))?;
        let (literal, rest) = operand(tail);
        options = rest;
        let bound = coordinate(literal, analysis)?;
        match key.trim().to_ascii_uppercase().as_str() {
            "FROM" if from.is_none() => from = Some(bound),
            "TO" if to.is_none() => to = Some(bound),
            _ => return Err(invalid("expected at most one FROM and one TO")),
        }
    }
    if analysis == AnalysisKind::Dc {
        if from.is_some() && from == to {
            return Err(invalid("DC FROM and TO must be distinct"));
        }
    } else if to.is_some_and(|end| end <= from.unwrap_or(0.0)) {
        return Err(invalid("TO must be greater than FROM"));
    }
    Ok(MeasureType::Window {
        statistic,
        from,
        to,
    })
}

pub(super) fn crossing(probe: String, options: &str) -> Result<Crossing> {
    let condition = options
        .trim_start()
        .strip_prefix('=')
        .ok_or_else(|| invalid("WHEN requires a probe equal to a threshold"))?;
    let (level, rest) = operand(condition);
    let threshold =
        literal_value(level).ok_or_else(|| invalid("WHEN requires a finite threshold literal"))?;
    edge_options(probe, rest, Some(threshold))
}

fn timing_event(text: &str) -> Result<TimingEvent> {
    if let Some((key, value)) = text.split_once('=') {
        if key.trim().eq_ignore_ascii_case("AT") {
            let at = literal_value(value.trim())
                .ok_or_else(|| invalid("TRIG or TARG AT requires a single finite time literal"))?;
            return Ok(TimingEvent::At(at));
        }
    }
    let (probe, options) = measurement_probe(text, AnalysisKind::Tran)?;
    if !options.starts_with(' ') {
        return Err(invalid("TRIG or TARG probe requires an edge selector"));
    }
    Ok(TimingEvent::Crossing(edge_options(probe, options, None)?))
}

// WHEN supplies the threshold directly. TRIG and TARG use an optional VAL
// parameter and require an explicit edge selector.
fn edge_options(probe: String, mut rest: &str, mut threshold: Option<f64>) -> Result<Crossing> {
    let when = threshold.is_some();
    let mut delay = None;
    let mut selector = None;
    while !rest.trim_start().is_empty() {
        let (key, tail) = rest
            .split_once('=')
            .ok_or_else(|| invalid("expected crossing option=value"))?;
        let (value, next) = operand(tail);
        rest = next;
        let edge = match key.trim().to_ascii_uppercase().as_str() {
            "VAL" if !when && threshold.is_none() => {
                threshold = Some(
                    literal_value(value)
                        .ok_or_else(|| invalid("VAL requires a finite threshold literal"))?,
                );
                continue;
            }
            "TD" => {
                if delay.is_some() {
                    return Err(invalid("duplicate crossing delay TD"));
                }
                delay = Some(
                    literal_value(value)
                        .filter(|v| *v >= 0.0)
                        .ok_or_else(|| invalid("TD requires a nonnegative time literal"))?,
                );
                continue;
            }
            "RISE" => Edge::Rising,
            "FALL" => Edge::Falling,
            "CROSS" => Edge::Either,
            _ => return Err(invalid("invalid or repeated crossing option")),
        };
        if selector.is_some() {
            return Err(invalid("specify only one RISE, FALL or CROSS selector"));
        }
        let count = if value.eq_ignore_ascii_case("LAST") {
            None
        } else {
            Some(
                value
                    .parse::<usize>()
                    .ok()
                    .filter(|n| *n > 0 && value.bytes().all(|c| c.is_ascii_digit()))
                    .ok_or_else(|| invalid("crossing count must be a positive integer or LAST"))?,
            )
        };
        selector = Some((edge, count));
    }
    let (edge, count) = match selector {
        Some(selector) => selector,
        None if when => (Edge::Either, Some(1)),
        None => return Err(invalid("TRIG or TARG probe requires RISE, FALL or CROSS")),
    };
    Ok(Crossing {
        probe,
        threshold: threshold.unwrap_or(0.0),
        edge,
        count,
        delay,
    })
}
