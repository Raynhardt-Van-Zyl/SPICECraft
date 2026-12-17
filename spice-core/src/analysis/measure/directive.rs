use super::{AnalysisKind, Crossing, Edge, MeasureType, Measurement, TimingEvent, WindowStatistic};
use crate::{decimal::literal_value, parser::NetlistParser, Result, SpicError};

impl Measurement {
    /// Decode one .MEAS or .MEASURE voltage request. Node lookup happens
    /// during evaluation, so the names keep their original spelling.
    pub fn from_directive(line: &str) -> Result<Self> {
        let line = line.trim();
        if line.contains(['\r', '\n']) {
            return Err(invalid("expected one directive per line"));
        }
        let parts = NetlistParser::split_line_before_comment(line);
        let [keyword, analysis, name, operation, tail @ ..] = parts.as_slice() else {
            return Err(invalid(
                "expected analysis, name, operation and voltage probe",
            ));
        };
        if !keyword.eq_ignore_ascii_case(".MEAS") && !keyword.eq_ignore_ascii_case(".MEASURE") {
            return Err(invalid("expected .MEAS or .MEASURE"));
        }
        let analysis_type = match analysis.to_ascii_uppercase().as_str() {
            "TRAN" => AnalysisKind::Tran,
            "AC" => AnalysisKind::Ac,
            _ => return Err(invalid("only TRAN and AC are supported")),
        };
        if !valid_name(name) {
            return Err(invalid("invalid measurement name"));
        }
        let tail = tail.join(" ");
        if analysis_type == AnalysisKind::Tran && operation.eq_ignore_ascii_case("TRIG") {
            // Only search for the separator after the trigger probe. Its
            // node name could itself be TARG, even with internal spaces.
            let options = if tail.starts_with(['V', 'v']) {
                NetlistParser::voltage_probe(&tail)
                    .ok_or_else(|| invalid("TRIG requires a voltage probe or AT=time"))?
                    .2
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
        let (expr, options) = super::voltage_probe(&tail)?;
        let operation = operation.to_ascii_uppercase();
        let measure_type = match (analysis_type, operation.as_str()) {
            (AnalysisKind::Ac, "MAX" | "MIN") if !options.is_empty() => {
                return Err(invalid("unexpected options after AC voltage probe"));
            }
            (AnalysisKind::Ac, "MAX") => MeasureType::Max,
            (AnalysisKind::Ac, "MIN") => MeasureType::Min,
            (AnalysisKind::Tran, "MAX") => statistic(WindowStatistic::Max, options)?,
            (AnalysisKind::Tran, "MIN") => statistic(WindowStatistic::Min, options)?,
            (AnalysisKind::Tran, "PP") => statistic(WindowStatistic::PeakToPeak, options)?,
            (AnalysisKind::Tran, "RMS") => statistic(WindowStatistic::Rms, options)?,
            (AnalysisKind::Tran, "AVG") => statistic(WindowStatistic::Average, options)?,
            (AnalysisKind::Tran, "INTEG") => statistic(WindowStatistic::Integral, options)?,
            (AnalysisKind::Tran, "WHEN") => MeasureType::When {
                condition: crossing(expr.clone(), options)?,
                find: None,
            },
            (AnalysisKind::Tran, "FIND") => {
                let when = options
                    .strip_prefix(' ')
                    .and_then(|s| s.split_once(' '))
                    .filter(|(keyword, _)| keyword.eq_ignore_ascii_case("WHEN"));
                if let Some((_, tail)) = when {
                    let (probe, options) = voltage_probe(tail)?;
                    MeasureType::When {
                        condition: crossing(probe, options)?,
                        find: Some(expr.clone()),
                    }
                } else {
                    MeasureType::FindAt {
                        expr: expr.clone(),
                        at: find_time(options)?,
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

fn find_time(options: &str) -> Result<f64> {
    options
        .strip_prefix(' ')
        .and_then(|rest| rest.split_once('='))
        .filter(|(key, _)| key.trim().eq_ignore_ascii_case("AT"))
        .and_then(|(_, value)| literal_value(value.trim()))
        .filter(|at| *at >= 0.0)
        .ok_or_else(|| invalid("TRAN FIND requires AT=<nonnegative time literal> or WHEN"))
}

fn operand(input: &str) -> (&str, &str) {
    let input = input.trim_start();
    input.split_once(char::is_whitespace).unwrap_or((input, ""))
}

fn statistic(statistic: WindowStatistic, mut options: &str) -> Result<MeasureType> {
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
            .ok_or_else(|| invalid("expected FROM=time or TO=time"))?;
        let (literal, rest) = operand(tail);
        options = rest;
        let bound = literal_value(literal)
            .filter(|t| *t >= 0.0)
            .ok_or_else(|| invalid("FROM and TO require nonnegative time literals"))?;
        match key.trim().to_ascii_uppercase().as_str() {
            "FROM" if from.is_none() => from = Some(bound),
            "TO" if to.is_none() => to = Some(bound),
            _ => return Err(invalid("expected at most one FROM and one TO")),
        }
    }
    if to.is_some_and(|end| end <= from.unwrap_or(0.0)) {
        return Err(invalid("TO must be later than FROM"));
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
        .ok_or_else(|| invalid("WHEN requires a voltage probe equal to a threshold"))?;
    let (level, rest) = operand(condition);
    let threshold = literal_value(level)
        .ok_or_else(|| invalid("WHEN requires a finite voltage threshold literal"))?;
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
    let (probe, options) = voltage_probe(text)?;
    if !options.starts_with(' ') {
        return Err(invalid(
            "TRIG or TARG voltage probe requires an edge selector",
        ));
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
                        .ok_or_else(|| invalid("VAL requires a finite voltage literal"))?,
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
        None => {
            return Err(invalid(
                "TRIG or TARG voltage probe requires RISE, FALL or CROSS",
            ))
        }
    };
    Ok(Crossing {
        probe,
        threshold: threshold.unwrap_or(0.0),
        edge,
        count,
        delay,
    })
}
