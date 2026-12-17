use super::chrono_lite_date;
use nalgebra::DVector;
use num_complex::Complex64;
use std::collections::HashSet;
use std::fs::File;
use std::io::{self, BufWriter, Write};

/// Writes a single ngspice ASCII raw plot. Node names may be bare or already
/// formatted as voltage vectors, for example `out` or `v(out)`.
pub struct RawFileWriter {
    filename: String,
}

impl RawFileWriter {
    pub fn new(filename: &str) -> Self {
        Self {
            filename: filename.to_string(),
        }
    }

    pub fn write_dc_results(
        &self,
        node_names: &[String],
        voltages: &DVector<f64>,
    ) -> io::Result<()> {
        self.write_plot(
            "DC Operating Point",
            None,
            node_names,
            std::slice::from_ref(voltages),
        )
    }

    pub fn write_ac_results(
        &self,
        frequency: &[f64],
        node_names: &[String],
        voltages: &[DVector<Complex64>],
    ) -> io::Result<()> {
        self.write_plot(
            "AC Analysis",
            Some(("frequency", frequency)),
            node_names,
            voltages,
        )
    }

    pub fn write_transient_results(
        &self,
        time_points: &[f64],
        node_names: &[String],
        voltages: &[DVector<f64>],
    ) -> io::Result<()> {
        self.write_plot(
            "Transient Analysis",
            Some(("time", time_points)),
            node_names,
            voltages,
        )
    }

    fn write_plot<T: RawValue>(
        &self,
        plot: &str,
        axis: Option<(&str, &[f64])>,
        node_names: &[String],
        voltages: &[DVector<T>],
    ) -> io::Result<()> {
        // Complete all input checks before opening a possibly existing file.
        if node_names.is_empty() || voltages.is_empty() {
            return Err(invalid("a raw plot requires at least one node and point"));
        }
        let names = voltage_names(node_names)?;
        if let Some((kind, values)) = axis {
            if values.len() != voltages.len() {
                return Err(invalid(format!(
                    "{kind} count does not match voltage row count"
                )));
            }
            if values.iter().any(|value| !value.is_finite()) {
                return Err(invalid(format!("non-finite {kind} in raw plot")));
            }
        }
        for (point, row) in voltages.iter().enumerate() {
            if row.len() != names.len() {
                return Err(invalid(format!(
                    "expected {} voltages at point {point}, got {}",
                    names.len(),
                    row.len()
                )));
            }
            if let Some(column) = row.iter().position(|value| !value.finite()) {
                return Err(invalid(format!(
                    "non-finite {} at point {point}",
                    names[column]
                )));
            }
        }

        let mut writer = BufWriter::new(File::create(&self.filename)?);
        let offset = usize::from(axis.is_some());
        let title = if axis.is_some() { plot } else { "DC Analysis" };
        writeln!(writer, "Title: {title} Results")?;
        writeln!(writer, "Date: {}", chrono_lite_date())?;
        writeln!(writer, "Plotname: {plot}")?;
        writeln!(writer, "Flags: {}", T::FLAGS)?;
        writeln!(writer, "No. Variables: {}", names.len() + offset)?;
        writeln!(writer, "No. Points: {}", voltages.len())?;
        writeln!(writer, "Variables:")?;
        if let Some((kind, _)) = axis {
            writeln!(writer, "\t0 {kind} {kind}")?;
        }
        for (column, name) in names.iter().enumerate() {
            writeln!(writer, "\t{} {name} voltage", column + offset)?;
        }
        writeln!(writer, "Values:")?;
        for (point, row) in voltages.iter().enumerate() {
            write!(writer, " {point}")?;
            if let Some((_, values)) = axis {
                // In a complex plot even the frequency has an imaginary part.
                T::from(values[point]).write_to(&mut writer)?;
            }
            for &value in row {
                value.write_to(&mut writer)?;
            }
            writeln!(writer)?;
        }
        writer.flush()
    }
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}

fn voltage_names(names: &[String]) -> io::Result<Vec<String>> {
    let mut seen = HashSet::new();
    names
        .iter()
        .map(|name| {
            let node = name
                .strip_prefix("v(")
                .or_else(|| name.strip_prefix("V("))
                .and_then(|s| s.strip_suffix(')'))
                .unwrap_or(name);
            if node.is_empty() || node.contains(|c: char| c.is_control() || c.is_whitespace()) {
                return Err(invalid("raw node names must be nonempty tokens"));
            }
            if !seen.insert(node.to_ascii_lowercase()) {
                return Err(invalid(format!("duplicate raw voltage name '{name}'")));
            }
            Ok(format!("v({node})"))
        })
        .collect()
}

// Seventeen significant decimal digits round-trip every finite binary64 value.
trait RawValue: nalgebra::Scalar + Copy + From<f64> {
    const FLAGS: &'static str;
    fn finite(self) -> bool;
    fn write_to(self, writer: &mut impl Write) -> io::Result<()>;
}

impl RawValue for f64 {
    const FLAGS: &'static str = "real";

    fn finite(self) -> bool {
        self.is_finite()
    }

    fn write_to(self, writer: &mut impl Write) -> io::Result<()> {
        writeln!(writer, "\t{self:.16e}")
    }
}

impl RawValue for Complex64 {
    const FLAGS: &'static str = "complex";

    fn finite(self) -> bool {
        self.is_finite()
    }

    fn write_to(self, writer: &mut impl Write) -> io::Result<()> {
        writeln!(writer, "\t{:.16e},{:.16e}", self.re, self.im)
    }
}
