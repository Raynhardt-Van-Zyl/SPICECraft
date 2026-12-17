use super::chrono_lite_date;
use nalgebra::DVector;
use num_complex::Complex64;
use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::iter::once;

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

    pub fn write_dc_results(
        &self,
        node_names: &[String],
        voltages: &DVector<f64>,
    ) -> io::Result<()> {
        validate("DC", 1, node_names, std::slice::from_ref(voltages))?;
        let mut writer = self.writer()?;
        write_header(&mut writer, None, node_names, &[""])?;
        write_values(&mut writer, voltages.iter().copied())?;
        writer.flush()
    }

    /// Writes frequency followed by magnitude (V) and phase (degrees) for each node.
    pub fn write_ac_results(
        &self,
        frequency: &[f64],
        node_names: &[String],
        voltages: &[DVector<Complex64>],
    ) -> io::Result<()> {
        validate("AC", frequency.len(), node_names, voltages)?;
        let mut writer = self.writer()?;
        write_ac(
            &mut writer,
            frequency,
            node_names,
            voltages,
            AcFormat::Polar,
        )?;
        writer.flush()
    }

    pub fn write_transient_results(
        &self,
        time_points: &[f64],
        node_names: &[String],
        voltages: &[DVector<f64>],
    ) -> io::Result<()> {
        validate("transient", time_points.len(), node_names, voltages)?;
        let mut writer = self.writer()?;
        write_transient(&mut writer, time_points, node_names, voltages)?;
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
        validate("AC", frequency.len(), node_names, ac_voltages)?;
        validate(
            "transient",
            time_points.len(),
            node_names,
            transient_voltages,
        )?;
        let mut writer = self.writer()?;

        writeln!(writer, "=== SPICE Simulation Data Export ===")?;
        writeln!(writer, "Generated: {}", chrono_lite_date())?;
        writeln!(writer)?;

        if !frequency.is_empty() {
            writeln!(writer, "=== AC Analysis ===")?;
            write_ac(
                &mut writer,
                frequency,
                node_names,
                ac_voltages,
                AcFormat::Cartesian,
            )?;
            writeln!(writer)?;
        }

        if !time_points.is_empty() {
            writeln!(writer, "=== Transient Analysis ===")?;
            write_transient(&mut writer, time_points, node_names, transient_voltages)?;
        }
        writer.flush()
    }
}

fn validate<T>(
    analysis: &str,
    points: usize,
    node_names: &[String],
    voltages: &[DVector<T>],
) -> io::Result<()> {
    if voltages.len() != points {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "{analysis} export has {points} points but {} voltage rows",
                voltages.len()
            ),
        ));
    }
    for (index, row) in voltages.iter().enumerate() {
        if row.len() != node_names.len() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "{analysis} export row {} has {} voltages for {} nodes",
                    index + 1,
                    row.len(),
                    node_names.len()
                ),
            ));
        }
    }
    Ok(())
}

fn write_header(
    writer: &mut impl Write,
    axis: Option<&str>,
    node_names: &[String],
    suffixes: &[&str],
) -> io::Result<()> {
    let mut separator = "";
    if let Some(axis) = axis {
        write!(writer, "{axis}")?;
        separator = ",";
    }
    for name in node_names {
        for suffix in suffixes {
            if name.is_empty() || name.contains([',', '"', '\r', '\n']) || name.trim() != name {
                write!(
                    writer,
                    "{separator}\"{}{suffix}\"",
                    name.replace('"', "\"\"")
                )?;
            } else {
                write!(writer, "{separator}{name}{suffix}")?;
            }
            separator = ",";
        }
    }
    writeln!(writer)
}

fn write_values(writer: &mut impl Write, values: impl Iterator<Item = f64>) -> io::Result<()> {
    let mut separator = "";
    for value in values {
        // Unspecified precision keeps enough digits for an f64 round trip.
        write!(writer, "{separator}{value:e}")?;
        separator = ",";
    }
    writeln!(writer)
}

enum AcFormat {
    Polar,
    Cartesian,
}

fn write_ac(
    writer: &mut impl Write,
    frequency: &[f64],
    node_names: &[String],
    voltages: &[DVector<Complex64>],
    format: AcFormat,
) -> io::Result<()> {
    let suffixes = match format {
        AcFormat::Polar => ["_mag (V)", "_phase (deg)"],
        AcFormat::Cartesian => ["_Re(V)", "_Im(V)"],
    };
    write_header(writer, Some("Frequency (Hz)"), node_names, &suffixes)?;
    for (&freq, row) in frequency.iter().zip(voltages) {
        let values = row.iter().flat_map(|value| match format {
            AcFormat::Polar => [value.norm(), value.arg().to_degrees()],
            AcFormat::Cartesian => [value.re, value.im],
        });
        write_values(writer, once(freq).chain(values))?;
    }
    Ok(())
}

fn write_transient(
    writer: &mut impl Write,
    time_points: &[f64],
    node_names: &[String],
    voltages: &[DVector<f64>],
) -> io::Result<()> {
    write_header(writer, Some("Time (s)"), node_names, &[""])?;
    for (&time, row) in time_points.iter().zip(voltages) {
        write_values(writer, once(time).chain(row.iter().copied()))?;
    }
    Ok(())
}
