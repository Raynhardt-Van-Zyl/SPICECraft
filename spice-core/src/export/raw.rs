use super::chrono_lite_date;
use crate::analysis::{DCSweepResult, StepResult, StepType};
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

#[derive(Clone, Copy)]
struct Scale<'a> {
    name: &'a str,
    kind: &'a str,
    values: &'a [f64],
}

impl Scale<'_> {
    fn vector_name(&self, voltages: &[String]) -> String {
        // On load, ngspice resolves v(out) to a bare vector named out
        // before trying the voltage vector. Keep the target in the title.
        let mut name = self.name.to_owned();
        if self.kind == "notype" {
            loop {
                let voltage = format!("v({name})");
                if !voltages.iter().any(|v| v.eq_ignore_ascii_case(&voltage)) {
                    break;
                }
                name.push_str("-sweep");
            }
        }
        name
    }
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
            "DC Analysis",
            "DC Operating Point",
            None,
            node_names,
            std::slice::from_ref(voltages),
        )
    }

    /// Write a DC transfer characteristic in the original sweep order.
    /// Source units follow the SPICE V/I designator, including scoped sources.
    pub fn write_dc_sweep_results(
        &self,
        node_names: &[String],
        result: &DCSweepResult,
    ) -> io::Result<()> {
        self.write_source_sweep(
            node_names,
            &result.source_name,
            &result.source_values,
            &result.node_voltages,
        )
    }

    /// Write DC trials with the exact source, parameter or Celsius scale
    /// recorded by the analysis. User parameters have no implied units.
    pub fn write_parameter_sweep_results(
        &self,
        node_names: &[String],
        result: &StepResult,
    ) -> io::Result<()> {
        let values = &result.step_values;
        let voltages = &result.node_voltages;
        match &result.step_type {
            StepType::Source { name } => {
                self.write_source_sweep(node_names, name, values, voltages)
            }
            StepType::Temp => self.write_plot(
                "DC Temperature Sweep (degC)",
                "DC transfer characteristic",
                Some(Scale {
                    name: "temp-sweep",
                    kind: "temp-sweep",
                    values,
                }),
                node_names,
                voltages,
            ),
            StepType::Param { name } => {
                validate_target(name)?;
                self.write_plot(
                    &format!("DC Parameter Sweep ({name})"),
                    "DC transfer characteristic",
                    Some(Scale {
                        name,
                        kind: "notype",
                        values,
                    }),
                    node_names,
                    voltages,
                )
            }
        }
    }

    fn write_source_sweep(
        &self,
        node_names: &[String],
        target: &str,
        values: &[f64],
        voltages: &[DVector<f64>],
    ) -> io::Result<()> {
        validate_target(target)?;
        // Flattened names are scoped as X1.X2.Vbias. A programmatic
        // source can have no SPICE designator, so leave its units unknown.
        let mut local = target;
        while local.starts_with(['X', 'x']) {
            let Some((_, rest)) = local.split_once('.') else {
                break;
            };
            local = rest;
        }
        let (name, kind) = match local.as_bytes().first() {
            Some(b'V' | b'v') => ("v(v-sweep)", "voltage"),
            Some(b'I' | b'i') => ("i(i-sweep)", "current"),
            _ => (target, "notype"),
        };
        self.write_plot(
            &format!("DC Source Sweep ({target})"),
            "DC transfer characteristic",
            Some(Scale { name, kind, values }),
            node_names,
            voltages,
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
            "AC Analysis",
            Some(Scale {
                name: "frequency",
                kind: "frequency",
                values: frequency,
            }),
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
            "Transient Analysis",
            Some(Scale {
                name: "time",
                kind: "time",
                values: time_points,
            }),
            node_names,
            voltages,
        )
    }

    fn write_plot<T: RawValue>(
        &self,
        title: &str,
        plot: &str,
        axis: Option<Scale<'_>>,
        node_names: &[String],
        voltages: &[DVector<T>],
    ) -> io::Result<()> {
        // Complete all input checks before opening a possibly existing file.
        if node_names.is_empty() || voltages.is_empty() {
            return Err(invalid("a raw plot requires at least one node and point"));
        }
        let names = voltage_names(node_names)?;
        if let Some(Scale { name, values, .. }) = axis {
            if names.iter().any(|node| node.eq_ignore_ascii_case(name)) {
                return Err(invalid(format!(
                    "raw scale '{name}' duplicates a voltage vector"
                )));
            }
            if values.len() != voltages.len() {
                return Err(invalid(format!(
                    "{name} count does not match voltage row count"
                )));
            }
            if values.iter().any(|value| !value.is_finite()) {
                return Err(invalid(format!("non-finite {name} in raw plot")));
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
        writeln!(writer, "Title: {title} Results")?;
        writeln!(writer, "Date: {}", chrono_lite_date())?;
        writeln!(writer, "Plotname: {plot}")?;
        writeln!(writer, "Flags: {}", T::FLAGS)?;
        writeln!(writer, "No. Variables: {}", names.len() + offset)?;
        writeln!(writer, "No. Points: {}", voltages.len())?;
        writeln!(writer, "Variables:")?;
        if let Some(scale) = axis {
            writeln!(writer, "\t0 {} {}", scale.vector_name(&names), scale.kind)?;
        }
        for (column, name) in names.iter().enumerate() {
            writeln!(writer, "\t{} {name} voltage", column + offset)?;
        }
        writeln!(writer, "Values:")?;
        for (point, row) in voltages.iter().enumerate() {
            write!(writer, " {point}")?;
            if let Some(Scale { values, .. }) = axis {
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

fn validate_target(name: &str) -> io::Result<()> {
    if name.is_empty() || name.contains(|c: char| c.is_control() || c.is_whitespace()) {
        return Err(invalid("raw sweep target must be a nonempty token"));
    }
    Ok(())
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
