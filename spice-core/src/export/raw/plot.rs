//! The ASCII layout of one RAW plot.
use super::{invalid, validate_name};
use crate::export::chrono_lite_date;
use num_complex::Complex64;
use std::{
    collections::HashSet,
    io::{self, Write},
};

/// ngspice reads a header line into a buffer of 512 bytes. It gives up on the
/// whole file at a longer variable.
const MAX_LINE: usize = 511;

pub(super) struct Column<'a, T> {
    pub name: String,
    pub kind: &'static str,
    at: Box<dyn Fn(usize) -> T + 'a>,
}

impl<'a, T> Column<'a, T> {
    pub fn new(name: impl Into<String>, kind: &'static str, at: impl Fn(usize) -> T + 'a) -> Self {
        Self {
            name: name.into(),
            kind,
            at: Box::new(at),
        }
    }
}

pub(super) struct Plot<'a, T> {
    pub title: &'a str,
    pub name: &'a str,
    pub points: usize,
    /// The scale comes first.
    pub columns: Vec<Column<'a, T>>,
}

impl<T: RawValue> Plot<'_, T> {
    pub fn validate_values(&self) -> io::Result<()> {
        for point in 0..self.points {
            let mut columns = self.columns.iter();
            if let Some(column) = columns.find(|column| !(column.at)(point).finite()) {
                return Err(invalid(format!(
                    "non-finite {} at point {point}",
                    column.name
                )));
            }
        }
        Ok(())
    }

    /// Refuse a name that a reader would split, cut off or take for another.
    pub fn validate_names(&self) -> io::Result<()> {
        let mut seen = HashSet::new();
        for (index, column) in self.columns.iter().enumerate() {
            let name = &column.name;
            validate_name(name)?;
            if variable_line(index, column, '\t').len() > MAX_LINE {
                return Err(invalid(format!(
                    "a name of {} bytes is too long for a RAW file",
                    name.len()
                )));
            }
            if !seen.insert(name.to_ascii_lowercase()) {
                return Err(invalid(format!("duplicate RAW variable '{name}'")));
            }
        }
        Ok(())
    }

    pub fn write(&self, writer: &mut impl Write, separator: char) -> io::Result<()> {
        writeln!(writer, "Title: {}", self.title)?;
        writeln!(writer, "Date: {}", chrono_lite_date())?;
        writeln!(writer, "Plotname: {}", self.name)?;
        writeln!(writer, "Flags: {}", T::FLAGS)?;
        writeln!(writer, "No. Variables: {}", self.columns.len())?;
        writeln!(writer, "No. Points: {}", self.points)?;
        writeln!(writer, "Variables:")?;
        for (index, column) in self.columns.iter().enumerate() {
            writer.write_all(variable_line(index, column, separator).as_bytes())?;
        }
        writeln!(writer, "Values:")?;
        for point in 0..self.points {
            write!(writer, " {point}")?;
            for column in &self.columns {
                (column.at)(point).write_to(writer)?;
            }
            writeln!(writer)?;
        }
        writer.flush()
    }
}

fn variable_line<T>(index: usize, column: &Column<'_, T>, separator: char) -> String {
    let (name, kind) = (&column.name, column.kind);
    format!("\t{index}{separator}{name}{separator}{kind}\n")
}

// Seventeen significant decimal digits round-trip every finite binary64 value.
pub(super) trait RawValue: nalgebra::Scalar + Copy + From<f64> {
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
