mod probes;
pub use probes::{
    write_ac_probe_csv, write_transient_csv_with_counts, write_transient_probe_csv,
    write_transient_probe_csv_with_counts,
};

use super::{chrono_lite_date, validate_grid, validate_nested_targets, SweepAxis};
use crate::{
    analysis::{DistoResult, FourierResult, PZResult, SeededMonteCarloResult, SensValue},
    engine::RunOutput,
};
use nalgebra::DVector;
use num_complex::Complex64;
use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::iter::once;

/// Export completed Monte Carlo trials in zero-based draw order.
/// The seed is kept as an integer even above 2^53. An optional limit adds
/// two columns for the inclusive signed threshold and a 0/1 pass flag.
pub fn write_seeded_trials_csv(
    writer: &mut impl Write,
    study: &SeededMonteCarloResult,
) -> io::Result<()> {
    if study.voltages.is_empty()
        || study.voltages.len() != study.summary.runs
        || !study.tolerance.is_finite()
        || study.tolerance < 0.
        || study.limit.is_some_and(|v| !v.is_finite())
        || study.voltages.iter().any(|v| !v.is_finite())
    {
        return Err(invalid(
            "invalid seeded trial count or non-finite trial data".into(),
        ));
    }
    let name = format!("V({}) (V)", study.summary.output_name);
    let mut columns = vec!["Trial", "Seed", "Tolerance", &name];
    if study.limit.is_some() {
        columns.extend(["Upper limit (V)", "Pass"]);
    }
    write_header(writer, columns, &[], &[])?;
    for (trial, &voltage) in study.voltages.iter().enumerate() {
        write!(
            writer,
            "{trial},{},{:e},{voltage:e}",
            study.seed, study.tolerance
        )?;
        if let Some(limit) = study.limit {
            write!(writer, ",{limit:e},{}", u8::from(voltage <= limit))?;
        }
        writeln!(writer)?;
    }
    writer.flush()
}

/// Stream one analysis as CSV and flush the writer. Invalid dimensions and
/// unsupported analyses return [io::ErrorKind::InvalidInput] before any bytes
/// are written. Exported numbers must be finite except for distortion levels
/// of exactly zero magnitude, represented as `-inf` in the dB columns.
///
/// Operating points, sweeps, AC and transient report node voltages. AC uses
/// magnitude and phase. Noise reports total output voltage density. Transfer
/// functions produce a single row. Poles precede zeros in the root table.
/// DC sensitivity rows include the output voltage or source current at bias.
/// Named measurements retain request order. Fourier repeats the spectrum
/// summary alongside each harmonic so the result remains a single table.
pub fn write_csv(writer: &mut impl Write, output: &RunOutput) -> io::Result<()> {
    validate_output(output)?;
    write_validated(writer, output)
}

/// Exports node voltages in the order supplied. All dimensions are checked
/// before the destination is opened, including both sections of a combined file.
pub struct CsvExporter {
    filename: String,
}

impl CsvExporter {
    pub fn new(filename: &str) -> Self {
        Self {
            filename: filename.to_string(),
        }
    }

    fn writer(&self) -> io::Result<BufWriter<File>> {
        File::create(&self.filename).map(BufWriter::new)
    }

    /// Write the same table as [write_csv], validating before creating the file.
    pub fn write_output(&self, output: &RunOutput) -> io::Result<()> {
        validate_output(output)?;
        write_validated(&mut self.writer()?, output)
    }

    pub fn write_dc_results(
        &self,
        node_names: &[String],
        voltages: &DVector<f64>,
    ) -> io::Result<()> {
        validate_dc(node_names, voltages)?;
        let mut writer = self.writer()?;
        write_dc(&mut writer, node_names, voltages)?;
        writer.flush()
    }

    /// Writes frequency followed by magnitude (V) and phase (degrees) for each node.
    pub fn write_ac_results(
        &self,
        frequency: &[f64],
        node_names: &[String],
        voltages: &[DVector<Complex64>],
    ) -> io::Result<()> {
        let rows = frequency.iter().copied().zip(voltages);
        validate_count("AC", frequency.len(), voltages.len())?;
        validate_ac(node_names, rows.clone(), AcFormat::Polar)?;
        let mut writer = self.writer()?;
        write_ac(&mut writer, node_names, rows, AcFormat::Polar)?;
        writer.flush()
    }

    pub fn write_transient_results(
        &self,
        time_points: &[f64],
        node_names: &[String],
        voltages: &[DVector<f64>],
    ) -> io::Result<()> {
        validate_series("transient", time_points, node_names, voltages)?;
        let mut writer = self.writer()?;
        write_series(&mut writer, "Time (s)", time_points, node_names, voltages)?;
        writer.flush()
    }

    /// Writes a sectioned report. AC values here are real and imaginary voltages.
    pub fn write_csv_combined(
        &self,
        time_points: &[f64],
        frequency: &[f64],
        node_names: &[String],
        ac_voltages: &[DVector<Complex64>],
        transient_voltages: &[DVector<f64>],
    ) -> io::Result<()> {
        let rows = frequency.iter().copied().zip(ac_voltages);
        validate_count("AC", frequency.len(), ac_voltages.len())?;
        validate_ac(node_names, rows.clone(), AcFormat::Cartesian)?;
        validate_series("transient", time_points, node_names, transient_voltages)?;
        let mut writer = self.writer()?;

        writeln!(writer, "=== SPICE Simulation Data Export ===")?;
        writeln!(writer, "Generated: {}", chrono_lite_date())?;
        writeln!(writer)?;

        if !frequency.is_empty() {
            writeln!(writer, "=== AC Analysis ===")?;
            write_ac(&mut writer, node_names, rows, AcFormat::Cartesian)?;
            writeln!(writer)?;
        }

        if !time_points.is_empty() {
            writeln!(writer, "=== Transient Analysis ===")?;
            write_series(
                &mut writer,
                "Time (s)",
                time_points,
                node_names,
                transient_voltages,
            )?;
        }
        writer.flush()
    }
}

fn invalid(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

fn validate_count(analysis: &str, points: usize, rows: usize) -> io::Result<()> {
    if rows != points {
        return Err(invalid(format!(
            "{analysis} export has {points} points but {rows} rows"
        )));
    }
    Ok(())
}

fn validate_row(analysis: &str, index: usize, nodes: &[String], columns: usize) -> io::Result<()> {
    if columns != nodes.len() {
        return Err(invalid(format!(
            "{analysis} export row {} has {columns} voltages for {} nodes",
            index + 1,
            nodes.len()
        )));
    }
    Ok(())
}

fn finite(analysis: &str, index: usize, values: impl IntoIterator<Item = f64>) -> io::Result<()> {
    if values.into_iter().any(|value| !value.is_finite()) {
        return Err(invalid(format!(
            "non-finite value in {analysis} export row {}",
            index + 1
        )));
    }
    Ok(())
}

fn validate_dc(nodes: &[String], voltages: &DVector<f64>) -> io::Result<()> {
    validate_row("DC", 0, nodes, voltages.len())?;
    finite("DC", 0, voltages.iter().copied())
}

fn validate_series(
    analysis: &str,
    axis: &[f64],
    nodes: &[String],
    voltages: &[DVector<f64>],
) -> io::Result<()> {
    validate_count(analysis, axis.len(), voltages.len())?;
    for (index, (&point, row)) in axis.iter().zip(voltages).enumerate() {
        validate_row(analysis, index, nodes, row.len())?;
        finite(analysis, index, once(point).chain(row.iter().copied()))?;
    }
    Ok(())
}

fn validate_ac<'a>(
    nodes: &[String],
    rows: impl Iterator<Item = (f64, &'a DVector<Complex64>)>,
    format: AcFormat,
) -> io::Result<()> {
    for (index, (frequency, row)) in rows.enumerate() {
        validate_row("AC", index, nodes, row.len())?;
        // Even finite components can overflow when converted to magnitude.
        let valid = row.iter().all(|v| match format {
            AcFormat::Polar => v.norm().is_finite(),
            AcFormat::Cartesian => v.is_finite(),
        });
        if !frequency.is_finite() || !valid {
            return Err(invalid(format!(
                "non-finite value in AC export row {}",
                index + 1
            )));
        }
    }
    Ok(())
}

fn roots(result: &PZResult) -> [(&'static str, &[f64], &[f64]); 2] {
    [
        ("pole", &result.pole_real, &result.pole_imag),
        ("zero", &result.zero_real, &result.zero_imag),
    ]
}

fn validate_measurements(values: impl Iterator<Item = f64>) -> io::Result<()> {
    for (index, value) in values.enumerate() {
        finite("measurement", index, [value])?;
    }
    Ok(())
}

fn validate_fourier(result: &FourierResult) -> io::Result<()> {
    if result.harmonics.is_empty() {
        return Err(invalid(
            "Fourier export requires at least one harmonic".into(),
        ));
    }
    finite(
        "Fourier",
        0,
        [
            result.fundamental_frequency,
            result.dc_component,
            result.thd,
            result.thd_percent,
            result.total_rms,
            result.signal_rms,
        ],
    )?;
    for (index, harmonic) in result.harmonics.iter().enumerate() {
        finite(
            "Fourier",
            index,
            [
                harmonic.frequency,
                harmonic.amplitude,
                harmonic.phase_degrees,
            ],
        )?;
    }
    Ok(())
}

fn validate_distortion(points: usize, results: &[DistoResult]) -> io::Result<()> {
    validate_count("distortion", points, results.len())?;
    let valid_db = |zero: bool, db: f64| {
        if zero {
            db == f64::NEG_INFINITY
        } else {
            db.is_finite()
        }
    };
    for (index, sample) in results.iter().enumerate() {
        let h2 = sample.second_harmonic_amplitude;
        let h3 = sample.third_harmonic_amplitude;
        let percent = sample.total_distortion_percent;
        finite(
            "distortion",
            index,
            [sample.frequency, sample.omega, h2, h3, percent],
        )?;
        // The percentage can underflow even when a harmonic is present.
        // Use the magnitudes to decide if the combined dB level is -inf.
        let silent = h2 == 0.0 && h3 == 0.0;
        if h2 < 0.0
            || h3 < 0.0
            || percent < 0.0
            || (silent && percent != 0.0)
            || !valid_db(h2 == 0.0, sample.second_harmonic_dB)
            || !valid_db(h3 == 0.0, sample.third_harmonic_dB)
            || !valid_db(silent, sample.total_distortion_dB)
        {
            return Err(invalid(format!(
                "invalid distortion levels in export row {}",
                index + 1
            )));
        }
    }
    Ok(())
}

fn validate_sensitivity(bias: f64, rows: &[SensValue]) -> io::Result<()> {
    finite("sensitivity", 0, [bias])?;
    for (index, row) in rows.iter().enumerate() {
        finite(
            "sensitivity",
            index,
            [row.sensitivity, row.normalized_sensitivity],
        )?;
    }
    Ok(())
}

fn validate_output(output: &RunOutput) -> io::Result<()> {
    match output {
        RunOutput::OperatingPoint { nodes, voltages } => validate_dc(nodes, voltages),
        RunOutput::DcSweep { nodes, result } => validate_series(
            "DC sweep",
            &result.source_values,
            nodes,
            &result.node_voltages,
        ),
        RunOutput::NestedDcSweep { nodes, result } => {
            validate_nested_targets(&result.inner_name, &result.outer_name)?;
            validate_grid(
                [
                    result.inner_values.as_slice(),
                    result.outer_values.as_slice(),
                ],
                result.node_voltages.len(),
            )?;
            for (index, row) in result.node_voltages.iter().enumerate() {
                validate_row("nested DC sweep", index, nodes, row.len())?;
                finite("nested DC sweep", index, row.iter().copied())?;
            }
            Ok(())
        }
        RunOutput::Ac {
            nodes,
            points,
            results,
            ..
        } => {
            validate_count("AC", *points, results.len())?;
            validate_ac(
                nodes,
                results.iter().map(|p| (p.frequency, &p.voltages)),
                AcFormat::Polar,
            )
        }
        RunOutput::Transient { nodes, result, .. } => {
            validate_series("transient", &result.time_points, nodes, &result.voltages)
        }
        RunOutput::ParameterSweep { nodes, result, .. } => validate_series(
            "parameter sweep",
            &result.step_values,
            nodes,
            &result.node_voltages,
        ),
        RunOutput::TransferFunction { result } => finite(
            "transfer function",
            0,
            [result.gain, result.input_impedance, result.output_impedance],
        ),
        RunOutput::Noise {
            points, results, ..
        } => {
            validate_count("noise", *points, results.len())?;
            for (index, point) in results.iter().enumerate() {
                finite("noise", index, [point.frequency, point.total_noise])?;
            }
            Ok(())
        }
        RunOutput::PoleZero { result } => {
            for (kind, real, imag) in roots(result) {
                if real.len() != imag.len() {
                    return Err(invalid(format!("{kind} real and imaginary counts differ")));
                }
                for (index, (&re, &im)) in real.iter().zip(imag).enumerate() {
                    finite(kind, index, [re, im])?;
                }
            }
            Ok(())
        }
        RunOutput::Sensitivity { result } => {
            validate_sensitivity(result.output_voltage, &result.sensitivities)
        }
        RunOutput::CurrentSensitivity { result } => {
            validate_sensitivity(result.output_current, &result.sensitivities)
        }
        RunOutput::Fourier { result, .. } => validate_fourier(result),
        RunOutput::Distortion {
            start,
            stop,
            points,
            results,
            ..
        } => {
            finite("distortion sweep", 0, [*start, *stop])?;
            validate_distortion(*points, results)
        }
        RunOutput::Measurements { results, .. } => {
            validate_measurements(results.iter().map(|result| result.value))
        }
        RunOutput::TransientMeasurements { results, .. } => {
            validate_measurements(results.iter().map(|result| result.value))
        }
        _ => Err(unsupported(output)),
    }
}

fn unsupported(output: &RunOutput) -> io::Error {
    invalid(format!(
        "unsupported CSV export analysis '{}'",
        output.kind()
    ))
}

fn sweep_header(axis: SweepAxis<'_>) -> String {
    match axis {
        SweepAxis::Temperature => "Temperature (degC)".into(),
        SweepAxis::Resistance(name) => format!("Resistance ({name}, ohm)"),
        SweepAxis::Voltage(name) | SweepAxis::Current(name) | SweepAxis::Source(name) => {
            format!("Source ({name})")
        }
        SweepAxis::Parameter(name) => format!("Parameter ({name})"),
    }
}

fn nested_header(target: &str) -> String {
    match SweepAxis::dc(target) {
        SweepAxis::Voltage(name) => format!("Voltage ({name}, V)"),
        SweepAxis::Current(name) => format!("Current ({name}, A)"),
        other => sweep_header(other),
    }
}

fn write_validated(writer: &mut impl Write, output: &RunOutput) -> io::Result<()> {
    match output {
        RunOutput::OperatingPoint { nodes, voltages } => write_dc(writer, nodes, voltages)?,
        RunOutput::DcSweep { nodes, result } => {
            write_series(
                writer,
                &sweep_header(SweepAxis::dc(&result.source_name)),
                &result.source_values,
                nodes,
                &result.node_voltages,
            )?;
        }
        RunOutput::NestedDcSweep { nodes, result } => {
            let inner = nested_header(&result.inner_name);
            let outer = nested_header(&result.outer_name);
            write_header(writer, [inner.as_str(), outer.as_str()], nodes, &[""])?;
            let width = result.inner_values.len();
            for (index, row) in result.node_voltages.iter().enumerate() {
                let xy = [
                    result.inner_values[index % width],
                    result.outer_values[index / width],
                ];
                write_values(writer, xy.into_iter().chain(row.iter().copied()))?;
            }
        }
        RunOutput::Ac { nodes, results, .. } => {
            write_ac(
                writer,
                nodes,
                results.iter().map(|p| (p.frequency, &p.voltages)),
                AcFormat::Polar,
            )?;
        }
        RunOutput::Transient { nodes, result, .. } => {
            write_series(
                writer,
                "Time (s)",
                &result.time_points,
                nodes,
                &result.voltages,
            )?;
        }
        RunOutput::ParameterSweep { nodes, result, .. } => {
            write_series(
                writer,
                &sweep_header(SweepAxis::step(&result.step_type)),
                &result.step_values,
                nodes,
                &result.node_voltages,
            )?;
        }
        RunOutput::TransferFunction { result } => {
            writeln!(
                writer,
                "Input source,Output node,Gain,Input impedance (ohm),Output impedance (ohm)"
            )?;
            write_text(writer, &result.input_source, "")?;
            write!(writer, ",")?;
            write_text(writer, &result.output_node, "")?;
            write!(writer, ",")?;
            write_values(
                writer,
                [result.gain, result.input_impedance, result.output_impedance],
            )?;
        }
        RunOutput::Noise { results, .. } => {
            writeln!(writer, "Frequency (Hz),Output noise (V/sqrt(Hz))")?;
            for point in results {
                write_values(writer, [point.frequency, point.total_noise])?;
            }
        }
        RunOutput::PoleZero { result } => {
            writeln!(writer, "Type,Real (rad/s),Imaginary (rad/s)")?;
            for (kind, real, imag) in roots(result) {
                for (&re, &im) in real.iter().zip(imag) {
                    write!(writer, "{kind},")?;
                    write_values(writer, [re, im])?;
                }
            }
        }
        RunOutput::Sensitivity { result } => write_sensitivity(
            writer,
            "Output node,DC bias (V)",
            &result.output_node,
            result.output_voltage,
            &result.sensitivities,
        )?,
        RunOutput::CurrentSensitivity { result } => write_sensitivity(
            writer,
            "Output source,DC bias (A)",
            &result.output_source,
            result.output_current,
            &result.sensitivities,
        )?,
        RunOutput::Fourier { node, result, .. } => write_fourier(writer, node, result)?,
        RunOutput::Distortion {
            reference_signal,
            results,
            ..
        } => {
            write_distortion(writer, reference_signal, results)?;
        }
        RunOutput::Measurements { results, .. } => {
            write_measurements(writer, results.iter().map(|r| (r.name.as_str(), r.value)))?;
        }
        RunOutput::TransientMeasurements { results, .. } => {
            write_measurements(writer, results.iter().map(|r| (r.name.as_str(), r.value)))?;
        }
        _ => return Err(unsupported(output)),
    }
    writer.flush()
}

fn write_distortion(
    writer: &mut impl Write,
    node: &str,
    results: &[DistoResult],
) -> io::Result<()> {
    writeln!(writer, "Reference node,Frequency (Hz),H2 peak (V),H2 (dB),H3 peak (V),H3 (dB),Total distortion (%),Total distortion (dB)")?;
    for sample in results {
        write_text(writer, node, "")?;
        write!(writer, ",")?;
        write_values(
            writer,
            [
                sample.frequency,
                sample.second_harmonic_amplitude,
                sample.second_harmonic_dB,
                sample.third_harmonic_amplitude,
                sample.third_harmonic_dB,
                sample.total_distortion_percent,
                sample.total_distortion_dB,
            ],
        )?;
    }
    Ok(())
}

fn write_sensitivity(
    writer: &mut impl Write,
    output_columns: &str,
    output_name: &str,
    bias: f64,
    rows: &[SensValue],
) -> io::Result<()> {
    writeln!(
        writer,
        "Element,Parameter,Sensitivity,Normalized sensitivity,{output_columns}"
    )?;
    for row in rows {
        write_text(writer, &row.element_name, "")?;
        write!(writer, ",")?;
        write_text(writer, &row.parameter, "")?;
        write!(
            writer,
            ",{:e},{:e},",
            row.sensitivity, row.normalized_sensitivity
        )?;
        write_text(writer, output_name, "")?;
        writeln!(writer, ",{bias:e}")?;
    }
    Ok(())
}

fn write_measurements<'a>(
    writer: &mut impl Write,
    rows: impl Iterator<Item = (&'a str, f64)>,
) -> io::Result<()> {
    writeln!(writer, "Name,Value")?;
    for (name, value) in rows {
        write_text(writer, name, "")?;
        writeln!(writer, ",{value:e}")?;
    }
    Ok(())
}

fn write_fourier(writer: &mut impl Write, node: &str, result: &FourierResult) -> io::Result<()> {
    writeln!(writer, "Harmonic,Frequency (Hz),Peak amplitude (V),Phase (deg),DC (V),THD (%),Combined harmonic RMS (V),Signal RMS (V),Node")?;
    let summary = format!(
        "{:e},{:e},{:e},{:e}",
        result.dc_component, result.thd_percent, result.total_rms, result.signal_rms
    );
    for harmonic in &result.harmonics {
        write!(
            writer,
            "{},{:e},{:e},{:e},{summary},",
            harmonic.harmonic, harmonic.frequency, harmonic.amplitude, harmonic.phase_degrees
        )?;
        write_text(writer, node, "")?;
        writeln!(writer)?;
    }
    Ok(())
}

fn write_text(writer: &mut impl Write, name: &str, suffix: &str) -> io::Result<()> {
    if name.is_empty() || name.contains([',', '"', '\r', '\n']) || name.trim() != name {
        write!(writer, "\"{}{suffix}\"", name.replace('"', "\"\""))
    } else {
        write!(writer, "{name}{suffix}")
    }
}

fn write_header<'a>(
    writer: &mut impl Write,
    axes: impl IntoIterator<Item = &'a str>,
    node_names: &[String],
    suffixes: &[&str],
) -> io::Result<()> {
    let mut separator = "";
    for axis in axes {
        write!(writer, "{separator}")?;
        write_text(writer, axis, "")?;
        separator = ",";
    }
    for name in node_names {
        for suffix in suffixes {
            write!(writer, "{separator}")?;
            write_text(writer, name, suffix)?;
            separator = ",";
        }
    }
    writeln!(writer)
}

fn write_values(writer: &mut impl Write, values: impl IntoIterator<Item = f64>) -> io::Result<()> {
    let mut separator = "";
    for value in values {
        // Unspecified precision keeps enough digits for an f64 round trip.
        write!(writer, "{separator}{value:e}")?;
        separator = ",";
    }
    writeln!(writer)
}

fn write_dc(writer: &mut impl Write, nodes: &[String], voltages: &DVector<f64>) -> io::Result<()> {
    write_header(writer, None, nodes, &[""])?;
    write_values(writer, voltages.iter().copied())
}

enum AcFormat {
    Polar,
    Cartesian,
}

fn write_ac<'a>(
    writer: &mut impl Write,
    node_names: &[String],
    rows: impl Iterator<Item = (f64, &'a DVector<Complex64>)>,
    format: AcFormat,
) -> io::Result<()> {
    let suffixes = match format {
        AcFormat::Polar => ["_mag (V)", "_phase (deg)"],
        AcFormat::Cartesian => ["_Re(V)", "_Im(V)"],
    };
    write_header(writer, Some("Frequency (Hz)"), node_names, &suffixes)?;
    for (freq, row) in rows {
        let values = row.iter().flat_map(|value| match format {
            AcFormat::Polar => [value.norm(), value.arg().to_degrees()],
            AcFormat::Cartesian => [value.re, value.im],
        });
        write_values(writer, once(freq).chain(values))?;
    }
    Ok(())
}

fn write_series(
    writer: &mut impl Write,
    axis: &str,
    points: &[f64],
    node_names: &[String],
    voltages: &[DVector<f64>],
) -> io::Result<()> {
    write_header(writer, Some(axis), node_names, &[""])?;
    for (&point, row) in points.iter().zip(voltages) {
        write_values(writer, once(point).chain(row.iter().copied()))?;
    }
    Ok(())
}
