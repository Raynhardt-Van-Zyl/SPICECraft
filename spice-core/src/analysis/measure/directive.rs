use super::{AnalysisKind, MeasureType, Measurement};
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
        let (expr, options) = super::voltage_probe(&tail)?;
        let operation = operation.to_ascii_uppercase();
        let measure_type = match (analysis_type, operation.as_str()) {
            (_, "MAX") => MeasureType::Max,
            (_, "MIN") => MeasureType::Min,
            (AnalysisKind::Tran, "PP") => MeasureType::Pp,
            (AnalysisKind::Tran, "RMS") => MeasureType::Rms,
            (AnalysisKind::Tran, "AVG") => MeasureType::Avg,
            (AnalysisKind::Tran, "INTEG") => MeasureType::Integr,
            (AnalysisKind::Tran, "FIND") => MeasureType::FindAt {
                expr: expr.clone(),
                at: find_time(options)?,
            },
            _ => {
                return Err(invalid(&format!(
                    "unsupported {analysis} operation '{operation}'"
                )))
            }
        };
        if operation != "FIND" && !options.is_empty() {
            return Err(invalid("unexpected options after voltage probe"));
        }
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
    let malformed = || invalid("expected V(node) or V(positive,negative)");
    let (nodes, tail) = text
        .strip_prefix(['V', 'v'])
        .and_then(|rest| rest.trim_start().strip_prefix('('))
        .and_then(|rest| rest.split_once(')'))
        .ok_or_else(malformed)?;
    let mut nodes = nodes.split(',').map(str::trim);
    let first = nodes
        .next()
        .filter(|s| valid_name(s))
        .ok_or_else(malformed)?;
    let expr = match nodes.next() {
        None => format!("V({first})"),
        Some(second) if valid_name(second) && nodes.next().is_none() => {
            format!("V({first},{second})")
        }
        _ => return Err(malformed()),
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
        .ok_or_else(|| invalid("TRAN FIND requires AT=<nonnegative time literal>"))
}
