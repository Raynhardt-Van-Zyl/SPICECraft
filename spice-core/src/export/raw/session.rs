//! Write the analysis of a session as one complete plot.
use super::{
    invalid, nested_scale,
    plot::{Column, Plot, RawValue},
    scale_columns, sweep_scale, voltage_columns, Scale,
};
use crate::{
    analysis::{measure::BranchTraces, ACResult, PZResult, TFResult},
    circuit::Circuit,
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    export::SweepAxis,
    netlist::AnalysisSpec,
};
use nalgebra::DVector;
use num_complex::Complex64;
use std::{
    collections::HashMap,
    io::{self, Write},
};

/// The bytes of a title that every reader keeps on its line.
const MAX_TITLE: usize = 400;

/// Check if [`write_raw`] supports the analysis of these cards. Reports and
/// tables with one row for each part do not fit in a RAW plot.
pub fn check_raw_support(cards: &[AnalysisSpec]) -> io::Result<()> {
    use AnalysisSpec::*;
    for card in cards {
        let directive = match card {
            Measure(_) => ".MEAS",
            Fourier(_) => ".FOUR",
            Sensitivity(_) => ".SENS",
            Distortion(_) | DistortionSweep(_) => ".DISTO",
            _ => continue,
        };
        return Err(invalid(format!(
            "a RAW file cannot hold {directive} results, write CSV instead"
        )));
    }
    Ok(())
}

/// Run the analysis of the session and write it as an ASCII RAW plot.
///
/// Operating points, `.DC`, `.STEP`, `.AC` and `.TRAN` have the node voltages
/// of [`write_csv`](crate::export::write_csv) and then the current of every
/// named branch, such as `i(V1)`, in the order of the parts. It flows into the
/// first terminal. `.NOISE`, `.TF` and `.PZ` use the vector names of ngspice.
///
/// Readers expect the plots of several analyses one after the other. Call this
/// from [`SimulationSession::visit_analyses`] with the same writer for that.
/// A failed or unsupported analysis and an unusable name leave no bytes.
///
/// ```
/// use spice_core::{engine::SimulationSession, export::write_raw};
///
/// let mut session = SimulationSession::from_netlist("V1 in 0 6\nR1 in out 1k\nR2 out 0 2k")?;
/// let mut file = Vec::new();
/// write_raw(&mut file, &mut session, "Divider")?;
/// let text = String::from_utf8(file)?;
/// assert!(text.starts_with("Title: Divider\n"));
/// assert!(text.contains("\t1\tv(out)\tvoltage\n\t2\ti(V1)\tcurrent\n"));
/// # Ok::<_, Box<dyn std::error::Error>>(())
/// ```
pub fn write_raw(
    writer: &mut impl Write,
    session: &mut SimulationSession,
    title: &str,
) -> io::Result<()> {
    check_raw_support(session.analyses())?;
    let title = title_line(title);
    let mut currents = BranchTraces::every();
    let output = session
        .run_recording(AnalysisRequest::Infer, &mut currents)
        .map_err(io::Error::other)?;
    let circuit = session.circuit();
    let currents: Vec<_> = currents.into_traces().collect();
    // The node table of an operating point, a sweep or a transient.
    let write_table = |writer: &mut _, name, axes: &[Scale<'_>], rows: &[DVector<f64>]| {
        let nodes = voltage_names(&output);
        let mut columns = scale_columns(axes, &nodes)?;
        columns.extend(voltage_columns(&nodes, |point| &rows[point], rows.len())?);
        for (name, branch) in branch_names(circuit, currents.iter().map(|(name, _)| name)) {
            let trace = &currents[branch].1;
            if trace.len() != rows.len() {
                return Err(invalid(format!("incomplete current trace for '{name}'")));
            }
            columns.push(Column::new(name, "current", |point| trace[point]));
        }
        write_plot(writer, &title, name, rows.len(), columns)
    };
    const SWEEP: &str = "DC transfer characteristic";
    match &output {
        RunOutput::OperatingPoint { voltages, .. } => write_table(
            writer,
            "Operating Point",
            &[],
            std::slice::from_ref(voltages),
        ),
        RunOutput::DcSweep { result, .. } => {
            let (_, name, kind) = sweep_scale(SweepAxis::dc(&result.source_name))?;
            let values = &result.source_values;
            let scale = Scale { name, kind, values };
            write_table(writer, SWEEP, &[scale], &result.node_voltages)
        }
        RunOutput::NestedDcSweep { result, .. } => {
            let (inner, inner_kind) = nested_scale(&result.inner_name);
            let (outer, outer_kind) = nested_scale(&result.outer_name);
            let axes = [
                Scale {
                    name: &inner,
                    kind: inner_kind,
                    values: &result.inner_values,
                },
                Scale {
                    name: &outer,
                    kind: outer_kind,
                    values: &result.outer_values,
                },
            ];
            write_table(writer, SWEEP, &axes, &result.node_voltages)
        }
        RunOutput::ParameterSweep { result, .. } => {
            let (_, name, kind) = sweep_scale(SweepAxis::step(&result.step_type))?;
            let values = &result.step_values;
            let scale = Scale { name, kind, values };
            write_table(writer, SWEEP, &[scale], &result.node_voltages)
        }
        RunOutput::Transient { result, .. } => {
            let time = Scale {
                name: "time",
                kind: "time",
                values: &result.time_points,
            };
            write_table(writer, "Transient Analysis", &[time], &result.voltages)
        }
        RunOutput::Ac { results, .. } => {
            let columns = ac_columns(circuit, &voltage_names(&output), results)?;
            write_plot(writer, &title, "AC Analysis", results.len(), columns)
        }
        RunOutput::Noise { results, .. } => {
            let columns = vec![
                Column::new("frequency", "frequency", |point| results[point].frequency),
                Column::new("onoise_spectrum", "voltage-density", |point| {
                    results[point].total_noise
                }),
            ];
            let name = "Noise Spectral Density Curves";
            write_plot(writer, &title, name, results.len(), columns)
        }
        RunOutput::TransferFunction { result } => {
            let columns = transfer_columns(session.analyses(), result);
            write_plot(writer, &title, "Transfer Function", 1, columns)
        }
        RunOutput::PoleZero { result } => {
            let columns = root_columns(result);
            if columns.is_empty() {
                return Err(invalid(
                    "a RAW file cannot show that there are no poles and zeros, write CSV instead",
                ));
            }
            write_plot(writer, &title, "Pole-Zero Analysis", 1, columns)
        }
        other => Err(invalid(format!(
            "unsupported RAW analysis '{}'",
            other.kind()
        ))),
    }
}

fn write_plot<T: RawValue>(
    writer: &mut impl Write,
    title: &str,
    name: &str,
    points: usize,
    columns: Vec<Column<'_, T>>,
) -> io::Result<()> {
    let plot = Plot {
        title,
        name,
        points,
        columns,
    };
    plot.validate_names()?;
    plot.validate_values()?;
    plot.write(writer, '\t')
}

fn voltage_names(output: &RunOutput) -> Vec<String> {
    let nodes = output.nodes().iter();
    nodes.map(|node| format!("v({node})")).collect()
}

/// Name the branches as `i(V1)` in the order of the deck, each with its
/// position in the solution, which has lowercase names in any order.
fn branch_names<'a>(
    circuit: &Circuit,
    solved: impl Iterator<Item = &'a String>,
) -> Vec<(String, usize)> {
    let elements = circuit.elements().iter().enumerate();
    let authored: HashMap<_, _> = elements
        .map(|(position, element)| {
            let name = element.get_name();
            (name.to_ascii_lowercase(), (position, name))
        })
        .collect();
    let mut names: Vec<_> = solved
        .enumerate()
        .map(|(branch, key)| {
            let unknown = (usize::MAX, key.as_str());
            let (position, name) = authored.get(key).copied().unwrap_or(unknown);
            (position, format!("i({name})"), branch)
        })
        .collect();
    names.sort_unstable();
    names
        .into_iter()
        .map(|(_, name, branch)| (name, branch))
        .collect()
}

fn ac_columns<'a>(
    circuit: &Circuit,
    nodes: &[String],
    results: &'a [ACResult],
) -> io::Result<Vec<Column<'a, Complex64>>> {
    let mut columns = vec![Column::new("frequency", "frequency", |point| {
        // In a complex plot even the frequency has an imaginary part.
        Complex64::from(results[point].frequency)
    })];
    let rows = |point: usize| &results[point].voltages;
    columns.extend(voltage_columns(nodes, rows, results.len())?);
    let first = results.first();
    let keys: Vec<_> = first.map_or_else(Vec::new, |p| p.branch_currents.keys().collect());
    for (name, branch) in branch_names(circuit, keys.iter().copied()) {
        let key = keys[branch];
        if results.iter().any(|p| !p.branch_currents.contains_key(key)) {
            return Err(invalid(format!("incomplete current trace for '{name}'")));
        }
        columns.push(Column::new(name, "current", move |point: usize| {
            results[point].branch_currents[key]
        }));
    }
    Ok(columns)
}

/// ngspice puts the input source and the output in the names. The gain has no
/// type here, as its unit follows from both.
fn transfer_columns<'a>(cards: &[AnalysisSpec], result: &'a TFResult) -> Vec<Column<'a, f64>> {
    let output = cards.iter().find_map(|card| match card {
        AnalysisSpec::CurrentTransfer { output_source, .. } => {
            Some(format!("{output_source}#output_impedance"))
        }
        AnalysisSpec::DifferentialTransfer {
            output_positive,
            output_negative,
            ..
        } => Some(format!(
            "output_impedance_at_v({output_positive},{output_negative})"
        )),
        AnalysisSpec::TransferFunction { output_node, .. } => {
            Some(format!("output_impedance_at_v({output_node})"))
        }
        _ => None,
    });
    vec![
        Column::new("transfer_function", "notype", |_| result.gain),
        Column::new(
            format!("{}#input_impedance", result.input_source),
            "impedance",
            |_| result.input_impedance,
        ),
        Column::new(
            output.unwrap_or_else(|| "output_impedance".into()),
            "impedance",
            |_| result.output_impedance,
        ),
    ]
}

/// Poles and then zeros in rad/s, numbered from one like those of ngspice.
fn root_columns(result: &PZResult) -> Vec<Column<'_, Complex64>> {
    let roots = [
        ("pole", &result.pole_real, &result.pole_imag),
        ("zero", &result.zero_real, &result.zero_imag),
    ];
    let mut columns = Vec::new();
    for (kind, real, imag) in roots {
        for (index, (&re, &im)) in real.iter().zip(imag).enumerate() {
            let name = format!("{kind}({})", index + 1);
            columns.push(Column::new(name, kind, move |_| Complex64::new(re, im)));
        }
    }
    columns
}

/// Keep the title on one line that every reader can hold.
fn title_line(title: &str) -> String {
    let is_break = |c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}');
    let title = title.replace(is_break, " ");
    let title = title.trim();
    if title.len() <= MAX_TITLE {
        return title.into();
    }
    let kept = (0..=MAX_TITLE)
        .rev()
        .find(|&end| title.is_char_boundary(end));
    format!("{}...", &title[..kept.unwrap_or_default()])
}
