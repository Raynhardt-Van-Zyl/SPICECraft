use super::{write_header, write_values};
use crate::{
    analysis::measure::AcProbe,
    engine::{AnalysisRequest, SimulationSession},
    netlist::AnalysisSpec,
};
use std::{
    collections::HashSet,
    io::{self, Write},
    ops::ControlFlow,
};

/// Stream selected measurements from a session with exactly one AC sweep.
///
/// Supply one or more voltage or branch-current expressions in output order,
/// e.g. `&["V(out)", "VP(out)", "IR(V1)"]`. Columns use the AC measurement
/// projections, including radians for phase. Each number round-trips as an f64.
/// A later calculation or I/O failure can leave a prefix of the sweep in the
/// writer. Use [super::write_csv] with a completed analysis for batch export.
pub fn write_ac_probe_csv(
    writer: &mut impl Write,
    session: &SimulationSession,
    expressions: &[&str],
) -> io::Result<()> {
    if !matches!(session.analyses(), [AnalysisSpec::AcSweep { .. }])
        || session.control_block().is_some()
        || expressions.is_empty()
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "AC probe export requires one .AC sweep, one or more probes and no reports or controls",
        ));
    }
    let mut seen = HashSet::new();
    let mut probes = Vec::with_capacity(expressions.len());
    let mut headers = Vec::with_capacity(expressions.len());
    for &expr in expressions {
        let probe = AcProbe::new(session.circuit(), expr).map_err(io::Error::other)?;
        let expr = expr.trim();
        let key: String = expr.split_whitespace().collect();
        if !seen.insert(key.to_ascii_lowercase()) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("duplicate AC probe '{expr}'"),
            ));
        }
        headers.push(format!("{expr} ({})", probe.unit()));
        probes.push(probe);
    }

    let request = AnalysisRequest::infer_from_specs(session.analyses());
    let mut values = Vec::with_capacity(probes.len() + 1);
    let mut index = 0;
    let mut error = None;
    let _ = session
        .visit_ac(request, |point| {
            // Evaluate the complete row before publishing any of it, including
            // the header. The first sample also resolves branch-current names.
            values.clear();
            values.push(point.frequency);
            for probe in &probes {
                values.push(probe.read(&point, index)?);
            }
            let mut emit = || {
                if index == 0 {
                    write_header(writer, Some("Frequency (Hz)"), &headers, &[""])?;
                }
                write_values(writer, values.iter().copied())
            };
            if let Err(cause) = emit() {
                // Keep the original I/O error kind, particularly BrokenPipe.
                error = Some(cause);
                return Ok(ControlFlow::Break(()));
            }
            index += 1;
            Ok(ControlFlow::Continue(()))
        })
        .map_err(io::Error::other)?;
    match error {
        Some(cause) => Err(cause),
        None => writer.flush(),
    }
}
