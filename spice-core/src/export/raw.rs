use super::{chrono_lite_date, validate_grid, validate_nested_targets, SweepAxis};
use crate::analysis::{DCSweepResult, NestedDCSweepResult, StepResult};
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
    fn vector_name(&self, voltages: &[String], previous_axes: &[String]) -> String {
        // On load, ngspice resolves v(out) to a bare vector named out
        // before trying the voltage vector. A suffix added to avoid that
        // collision can itself match another coordinate of a nested sweep.
        let mut name = self.name.to_owned();
        if matches!(self.kind, "notype" | "res-sweep" | "temp-sweep") {
            loop {
                let voltage = format!("v({name})");
                if !voltages.iter().any(|v| v.eq_ignore_ascii_case(&voltage))
                    && !previous_axes.iter().any(|v| v.eq_ignore_ascii_case(&name))
                {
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
            &[],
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
        self.write_sweep(
            node_names,
            SweepAxis::dc(&result.source_name),
            &result.source_values,
            &result.node_voltages,
        )
    }

    /// Write an inner-first Cartesian DC sweep. Both coordinates are explicit
    /// in every row, and their vector names retain the target designators.
    pub fn write_nested_dc_sweep_results(
        &self,
        node_names: &[String],
        result: &NestedDCSweepResult,
    ) -> io::Result<()> {
        let coordinate = |target: &str| match SweepAxis::dc(target) {
            SweepAxis::Voltage(name) => (format!("v({name}-sweep)"), "voltage"),
            SweepAxis::Current(name) => (format!("i({name}-sweep)"), "current"),
            SweepAxis::Resistance(name) => (format!("{name}-sweep"), "res-sweep"),
            SweepAxis::Temperature => ("temp-sweep".into(), "temp-sweep"),
            SweepAxis::Source(name) | SweepAxis::Parameter(name) => {
                (format!("{name}-sweep"), "notype")
            }
        };
        validate_nested_targets(&result.inner_name, &result.outer_name)?;
        validate_target(&result.inner_name)?;
        validate_target(&result.outer_name)?;
        let (inner, inner_kind) = coordinate(&result.inner_name);
        let (outer, outer_kind) = coordinate(&result.outer_name);
        self.write_plot(
            &format!(
                "DC Nested Sweep ({}, {})",
                result.inner_name, result.outer_name
            ),
            "DC transfer characteristic",
            &[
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
            ],
            node_names,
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
        self.write_sweep(
            node_names,
            SweepAxis::step(&result.step_type),
            &result.step_values,
            &result.node_voltages,
        )
    }

    fn write_sweep(
        &self,
        node_names: &[String],
        axis: SweepAxis<'_>,
        values: &[f64],
        voltages: &[DVector<f64>],
    ) -> io::Result<()> {
        let (title, name, kind) = match axis {
            SweepAxis::Temperature => (
                "DC Temperature Sweep (degC)".into(),
                "temp-sweep",
                "temp-sweep",
            ),
            SweepAxis::Resistance(target) => {
                validate_target(target)?;
                (
                    format!("DC Resistance Sweep ({target})"),
                    "res-sweep",
                    "res-sweep",
                )
            }
            SweepAxis::Parameter(target) => {
                validate_target(target)?;
                (format!("DC Parameter Sweep ({target})"), target, "notype")
            }
            SweepAxis::Voltage(target) | SweepAxis::Current(target) | SweepAxis::Source(target) => {
                validate_target(target)?;
                let (name, kind) = match axis {
                    SweepAxis::Voltage(_) => ("v(v-sweep)", "voltage"),
                    SweepAxis::Current(_) => ("i(i-sweep)", "current"),
                    _ => (target, "notype"),
                };
                (format!("DC Source Sweep ({target})"), name, kind)
            }
        };
        self.write_plot(
            &title,
            "DC transfer characteristic",
            &[Scale { name, kind, values }],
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
            &[Scale {
                name: "frequency",
                kind: "frequency",
                values: frequency,
            }],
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
            &[Scale {
                name: "time",
                kind: "time",
                values: time_points,
            }],
            node_names,
            voltages,
        )
    }

    fn write_plot<T: RawValue>(
        &self,
        title: &str,
        plot: &str,
        axes: &[Scale<'_>],
        node_names: &[String],
        voltages: &[DVector<T>],
    ) -> io::Result<()> {
        // Complete all input checks before opening a possibly existing file.
        if node_names.is_empty() || voltages.is_empty() {
            return Err(invalid("a raw plot requires at least one node and point"));
        }
        let names = voltage_names(node_names)?;
        validate_grid(axes.iter().map(|axis| axis.values), voltages.len())?;
        let mut axis_names = Vec::with_capacity(axes.len());
        for scale in axes {
            let name = scale.vector_name(&names, &axis_names);
            if names.iter().any(|node| node.eq_ignore_ascii_case(&name)) {
                return Err(invalid(format!(
                    "raw scale '{name}' duplicates a voltage vector"
                )));
            }
            axis_names.push(name);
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
        let offset = axes.len();
        writeln!(writer, "Title: {title} Results")?;
        writeln!(writer, "Date: {}", chrono_lite_date())?;
        writeln!(writer, "Plotname: {plot}")?;
        writeln!(writer, "Flags: {}", T::FLAGS)?;
        writeln!(writer, "No. Variables: {}", names.len() + offset)?;
        writeln!(writer, "No. Points: {}", voltages.len())?;
        writeln!(writer, "Variables:")?;
        for (column, scale) in axes.iter().enumerate() {
            writeln!(writer, "\t{column} {} {}", axis_names[column], scale.kind)?;
        }
        for (column, name) in names.iter().enumerate() {
            writeln!(writer, "\t{} {name} voltage", column + offset)?;
        }
        writeln!(writer, "Values:")?;
        for (point, row) in voltages.iter().enumerate() {
            write!(writer, " {point}")?;
            let mut index = point;
            for Scale { values, .. } in axes {
                // In a complex plot even the frequency has an imaginary part.
                T::from(values[index % values.len()]).write_to(&mut writer)?;
                index /= values.len();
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
