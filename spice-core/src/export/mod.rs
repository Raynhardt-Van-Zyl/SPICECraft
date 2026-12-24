mod csv;
mod raw;
mod utils;

pub use csv::{
    write_ac_probe_csv, write_csv, write_seeded_trials_csv, write_transient_csv_with_counts,
    write_transient_probe_csv, write_transient_probe_csv_with_counts, CsvExporter,
};
pub use raw::{check_raw_support, write_raw, RawFileWriter};

use crate::analysis::StepType;
use std::io;
use utils::chrono_lite_date;

enum SweepAxis<'a> {
    Temperature,
    Resistance(&'a str),
    Voltage(&'a str),
    Current(&'a str),
    Source(&'a str),
    Parameter(&'a str),
}

impl<'a> SweepAxis<'a> {
    // DC results retain the original target spelling. Classify the target
    // only for .DC, since an explicit step already carries its own type.
    fn dc(target: &'a str) -> Self {
        if target.eq_ignore_ascii_case("TEMP") {
            Self::Temperature
        } else if designator(target) == Some(b'R') {
            Self::Resistance(target)
        } else {
            Self::source(target)
        }
    }

    fn source(target: &'a str) -> Self {
        match designator(target) {
            Some(b'V') => Self::Voltage(target),
            Some(b'I') => Self::Current(target),
            _ => Self::Source(target),
        }
    }

    fn step(kind: &'a StepType) -> Self {
        match kind {
            StepType::Source { name } => Self::source(name),
            StepType::Param { name } => Self::Parameter(name),
            StepType::Temp => Self::Temperature,
        }
    }
}

fn validate_nested_targets(inner: &str, outer: &str) -> io::Result<()> {
    if inner.trim().is_empty() || outer.trim().is_empty() || inner.eq_ignore_ascii_case(outer) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "nested DC sweep requires two distinct targets",
        ));
    }
    Ok(())
}

// Cartesian sweep axes are stored once each, without expanding the grid.
fn validate_grid<'a>(axes: impl IntoIterator<Item = &'a [f64]>, rows: usize) -> io::Result<()> {
    let mut points = 1usize;
    for axis in axes {
        if axis.is_empty() || axis.iter().any(|value| !value.is_finite()) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "plot axes must be nonempty and finite",
            ));
        }
        points = points.checked_mul(axis.len()).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "plot dimensions overflow")
        })?;
    }
    if points != rows {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("plot has {points} points but {rows} voltage rows"),
        ));
    }
    Ok(())
}

// Flattened devices use X-instance scopes, e.g. X1.X2.Rload.
fn designator(mut target: &str) -> Option<u8> {
    while target.starts_with(['X', 'x']) {
        let (_, local) = target.split_once('.')?;
        target = local;
    }
    target.as_bytes().first().map(u8::to_ascii_uppercase)
}

#[cfg(test)]
mod tests {
    use super::*;
    use nalgebra::DVector;

    #[test]
    fn csv_export_propagates_file_creation_errors() {
        let directory = std::env::temp_dir();
        let exporter = CsvExporter::new(directory.to_str().unwrap());
        let node_names = vec!["V1".to_string(), "V2".to_string()];
        let voltages = DVector::from_vec(vec![1.0, 2.0]);
        assert!(exporter.write_dc_results(&node_names, &voltages).is_err());
    }
}
