mod plot;
mod session;
pub use session::{check_raw_support, write_raw};

use super::{validate_grid, validate_nested_targets, SweepAxis};
use crate::analysis::{DCSweepResult, NestedDCSweepResult, StepResult};
use nalgebra::DVector;
use num_complex::Complex64;
use plot::{Column, Plot, RawValue};
use std::collections::HashSet;
use std::fs::File;
use std::io::{self, BufWriter};

/// Writes a single ngspice ASCII raw plot. Node names may be bare or already
/// formatted as voltage vectors, for example `out` or `v(out)`.
pub struct RawFileWriter {
    filename: String,
}

#[derive(Clone, Copy)]
struct Scale<'a> {
    name: &'a str,
    kind: &'static str,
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

/// Repeat the first axis for each value of the next one. The scale names avoid
/// the given voltage names.
fn scale_columns<'a, T: RawValue>(
    axes: &[Scale<'a>],
    voltages: &[String],
) -> io::Result<Vec<Column<'a, T>>> {
    let mut names = Vec::with_capacity(axes.len());
    let mut columns = Vec::with_capacity(axes.len());
    let mut repeat = 1;
    for scale in axes {
        let name = scale.vector_name(voltages, &names);
        if voltages.iter().any(|node| node.eq_ignore_ascii_case(&name)) {
            return Err(invalid(format!(
                "raw scale '{name}' duplicates a voltage vector"
            )));
        }
        names.push(name.clone());
        let values = scale.values;
        // In a complex plot even the frequency has an imaginary part.
        columns.push(Column::new(name, scale.kind, move |point| {
            T::from(values[point / repeat % values.len()])
        }));
        repeat *= values.len();
    }
    Ok(columns)
}

fn voltage_columns<'a, T: RawValue>(
    names: &[String],
    rows: impl Fn(usize) -> &'a DVector<T> + Copy + 'a,
    points: usize,
) -> io::Result<Vec<Column<'a, T>>> {
    for point in 0..points {
        let count = rows(point).len();
        if count != names.len() {
            return Err(invalid(format!(
                "expected {} voltages at point {point}, got {count}",
                names.len(),
            )));
        }
    }
    let columns = names.iter().enumerate();
    Ok(columns
        .map(|(node, name)| Column::new(name, "voltage", move |point| rows(point)[node]))
        .collect())
}

/// The scale name and its type for one target of a nested sweep.
fn nested_scale(target: &str) -> (String, &'static str) {
    match SweepAxis::dc(target) {
        SweepAxis::Voltage(name) => (format!("v({name}-sweep)"), "voltage"),
        SweepAxis::Current(name) => (format!("i({name}-sweep)"), "current"),
        SweepAxis::Resistance(name) => (format!("{name}-sweep"), "res-sweep"),
        SweepAxis::Temperature => ("temp-sweep".into(), "temp-sweep"),
        SweepAxis::Source(name) | SweepAxis::Parameter(name) => (format!("{name}-sweep"), "notype"),
    }
}

/// The plot title, the scale name and its type.
fn sweep_scale(axis: SweepAxis<'_>) -> io::Result<(String, &str, &'static str)> {
    Ok(match axis {
        SweepAxis::Temperature => (
            "DC Temperature Sweep (degC)".into(),
            "temp-sweep",
            "temp-sweep",
        ),
        SweepAxis::Resistance(target) => {
            validate_name(target)?;
            (
                format!("DC Resistance Sweep ({target})"),
                "res-sweep",
                "res-sweep",
            )
        }
        SweepAxis::Parameter(target) => {
            validate_name(target)?;
            (format!("DC Parameter Sweep ({target})"), target, "notype")
        }
        SweepAxis::Voltage(target) | SweepAxis::Current(target) | SweepAxis::Source(target) => {
            validate_name(target)?;
            let (name, kind) = match axis {
                SweepAxis::Voltage(_) => ("v(v-sweep)", "voltage"),
                SweepAxis::Current(_) => ("i(i-sweep)", "current"),
                _ => (target, "notype"),
            };
            (format!("DC Source Sweep ({target})"), name, kind)
        }
    })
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
        validate_nested_targets(&result.inner_name, &result.outer_name)?;
        validate_name(&result.inner_name)?;
        validate_name(&result.outer_name)?;
        let (inner, inner_kind) = nested_scale(&result.inner_name);
        let (outer, outer_kind) = nested_scale(&result.outer_name);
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
        let (title, name, kind) = sweep_scale(axis)?;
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
        let mut columns = scale_columns(axes, &names)?;
        columns.extend(voltage_columns(
            &names,
            |point| &voltages[point],
            voltages.len(),
        )?);
        let plot = Plot {
            title: &format!("{title} Results"),
            name: plot,
            points: voltages.len(),
            columns,
        };
        plot.validate_values()?;
        plot.write(&mut BufWriter::new(File::create(&self.filename)?), ' ')
    }
}

fn validate_name(name: &str) -> io::Result<()> {
    if name.is_empty() || name.contains(|c: char| c.is_control() || c.is_whitespace()) {
        return Err(invalid("raw names must be nonempty tokens"));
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
            validate_name(node)?;
            if !seen.insert(node.to_ascii_lowercase()) {
                return Err(invalid(format!("duplicate raw voltage name '{name}'")));
            }
            Ok(format!("v({node})"))
        })
        .collect()
}
