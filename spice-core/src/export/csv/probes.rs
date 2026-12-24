use super::{finite, validate_row, write_header, write_values};
use crate::{
    analysis::{measure::SampleProbe, TransientStepCounts},
    engine::{AnalysisRequest, SimulationSession},
    netlist::AnalysisSpec,
    SpicError,
};
use std::{
    collections::HashSet,
    io::{self, Write},
    iter::once,
    ops::ControlFlow,
};

fn inferred_request(session: &SimulationSession) -> io::Result<AnalysisRequest> {
    // A prepared parameter deck may defer a malformed directive. Its valid
    // analysis specs alone would otherwise hide that error during export.
    session
        .validate_inferred_analysis()
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidInput, err))?;
    Ok(AnalysisRequest::infer_from_specs(session.analyses()))
}

/// Point at the card behind a failed run. A probe has no card.
fn visit_error(session: &SimulationSession, error: SpicError, is_probe: bool) -> io::Error {
    io::Error::other(match is_probe {
        true => error,
        false => session.locate(error),
    })
}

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
    let request = inferred_request(session)?;
    let mut rows = ProbeRows::new(session, expressions, Mode::Ac)?;
    let mut is_probe = false;
    let _ = session
        .visit_ac(request, |point| {
            let read = |probe: &SampleProbe<'_>, index| probe.read_ac(&point, index);
            rows.write(writer, point.frequency, read)
                .inspect_err(|_| is_probe = true)
        })
        .map_err(|error| visit_error(session, error, is_probe))?;
    rows.finish(writer)
}

/// Stream selected voltages and signed branch currents from one transient deck.
///
/// For example, `&["V(out)", "V(in,out)", "I(V1)"]` writes time in seconds,
/// two voltages in volts and current into V1's first terminal in amperes.
/// The deck supplies startup, output window and step limits. A calculation
/// failure leaves only previously emitted rows. I/O errors can truncate a row.
pub fn write_transient_probe_csv(
    writer: &mut impl Write,
    session: &SimulationSession,
    expressions: &[&str],
) -> io::Result<()> {
    write_transient_probe_csv_with_counts(
        writer,
        session,
        expressions,
        &mut TransientStepCounts::default(),
    )
}

/// Like [write_transient_probe_csv], recording the work of this single visit.
/// Counts reset before validation and include accepted steps before the saved
/// window and any accepted step whose probe or write fails.
pub fn write_transient_probe_csv_with_counts(
    writer: &mut impl Write,
    session: &SimulationSession,
    expressions: &[&str],
    counts: &mut TransientStepCounts,
) -> io::Result<()> {
    *counts = TransientStepCounts::default();
    let request = inferred_request(session)?;
    let mut rows = ProbeRows::new(session, expressions, Mode::Transient)?;
    let mut is_probe = false;
    let _ = session
        .visit_transient_with_counts(request, counts, |point| {
            let read = |probe: &SampleProbe<'_>, index| probe.read_transient(point, index);
            rows.write(writer, point.time, read)
                .inspect_err(|_| is_probe = true)
        })
        .map_err(|error| visit_error(session, error, is_probe))?;
    rows.finish(writer)
}

fn single_transient(session: &SimulationSession) -> bool {
    matches!(
        session.analyses(),
        [AnalysisSpec::Transient { .. }
            | AnalysisSpec::TransientWindow { .. }
            | AnalysisSpec::TransientUic { .. }]
    )
}

/// Stream the node voltage table of one transient analysis in the same format
/// as [super::write_csv]. Reports and controls are unsupported. Counts reset
/// before validation and include work before the saved window. A late solver
/// or I/O error can leave partial output and the counts at the point of failure.
pub fn write_transient_csv_with_counts(
    writer: &mut impl Write,
    session: &SimulationSession,
    counts: &mut TransientStepCounts,
) -> io::Result<()> {
    *counts = TransientStepCounts::default();
    let request = inferred_request(session)?;
    if !single_transient(session) || session.control_block().is_some() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "transient export requires one .TRAN analysis and no reports or controls",
        ));
    }
    let nodes = session.node_names();
    let mut index = 0;
    let mut output = Ok(());
    let _ = session
        .visit_transient_with_counts(request, counts, |point| {
            let values = once(point.time).chain(point.voltages.iter().copied());
            output = (|| {
                validate_row("transient", index, &nodes, point.voltages.len())?;
                finite("transient", index, values.clone())?;
                if index == 0 {
                    write_header(writer, Some("Time (s)"), &nodes, &[""])?;
                }
                write_values(writer, values)
            })();
            if output.is_err() {
                return Ok(ControlFlow::Break(()));
            }
            index += 1;
            Ok(ControlFlow::Continue(()))
        })
        .map_err(|error| visit_error(session, error, false))?;
    output?;
    writer.flush()
}

enum Mode {
    Ac,
    Transient,
}

struct ProbeRows<'a> {
    kind: &'static str,
    axis: &'static str,
    headers: Vec<String>,
    probes: Vec<SampleProbe<'a>>,
    values: Vec<f64>,
    index: usize,
    error: Option<io::Error>,
}

impl<'a> ProbeRows<'a> {
    fn new(session: &SimulationSession, expressions: &[&'a str], mode: Mode) -> io::Result<Self> {
        let (kind, axis, expected, valid) = match mode {
            Mode::Ac => (
                "AC",
                "Frequency (Hz)",
                ".AC sweep",
                matches!(session.analyses(), [AnalysisSpec::AcSweep { .. }]),
            ),
            Mode::Transient => (
                "transient",
                "Time (s)",
                ".TRAN analysis",
                single_transient(session),
            ),
        };
        if !valid || session.control_block().is_some() || expressions.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{kind} probe export requires one {expected}, one or more probes and no reports or controls"),
            ));
        }
        let mut seen = HashSet::new();
        let mut probes = Vec::with_capacity(expressions.len());
        let mut headers = Vec::with_capacity(expressions.len());
        for &expr in expressions {
            let probe = SampleProbe::new(session.circuit(), expr, matches!(mode, Mode::Ac))
                .map_err(io::Error::other)?;
            let expr = expr.trim();
            let key: String = expr.split_whitespace().collect();
            if !seen.insert(key.to_ascii_lowercase()) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("duplicate {kind} probe '{expr}'"),
                ));
            }
            headers.push(format!("{expr} ({})", probe.unit()));
            probes.push(probe);
        }

        Ok(Self {
            kind,
            axis,
            headers,
            probes,
            values: Vec::with_capacity(expressions.len() + 1),
            index: 0,
            error: None,
        })
    }

    fn write(
        &mut self,
        writer: &mut impl Write,
        coordinate: f64,
        read: impl Fn(&SampleProbe<'_>, usize) -> crate::Result<f64>,
    ) -> crate::Result<ControlFlow<()>> {
        // Resolve branch names and check even the last differential voltage
        // before publishing any part of a sample, including the first header.
        if !coordinate.is_finite() {
            return Err(SpicError::Analysis(format!(
                "non-finite {} at sample {}",
                self.axis, self.index
            )));
        }
        self.values.clear();
        self.values.push(coordinate);
        for (column, probe) in self.probes.iter().enumerate() {
            let value = read(probe, self.index)?;
            if !value.is_finite() {
                return Err(SpicError::Analysis(format!(
                    "non-finite {} probe at sample {} ({})",
                    self.kind, self.index, self.headers[column]
                )));
            }
            self.values.push(value);
        }
        let mut emit = || {
            if self.index == 0 {
                write_header(writer, Some(self.axis), &self.headers, &[""])?;
            }
            write_values(writer, self.values.iter().copied())
        };
        if let Err(cause) = emit() {
            // Keep the original I/O error kind, particularly BrokenPipe.
            self.error = Some(cause);
            return Ok(ControlFlow::Break(()));
        }
        self.index += 1;
        Ok(ControlFlow::Continue(()))
    }

    fn finish(self, writer: &mut impl Write) -> io::Result<()> {
        match self.error {
            Some(cause) => Err(cause),
            None => writer.flush(),
        }
    }
}
