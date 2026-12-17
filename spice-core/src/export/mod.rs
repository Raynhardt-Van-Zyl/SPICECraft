mod csv;
mod raw;
mod utils;

pub use csv::{write_csv, CsvExporter};
pub use raw::RawFileWriter;

use crate::analysis::StepType;
use utils::chrono_lite_date;

enum SweepAxis<'a> {
    Temperature,
    Resistance(&'a str),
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
            Self::Source(target)
        }
    }

    fn step(kind: &'a StepType) -> Self {
        match kind {
            StepType::Source { name } => Self::Source(name),
            StepType::Param { name } => Self::Parameter(name),
            StepType::Temp => Self::Temperature,
        }
    }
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
