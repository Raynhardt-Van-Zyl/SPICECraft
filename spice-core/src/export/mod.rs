mod csv;
mod raw;
mod utils;

pub use csv::{write_csv, CsvExporter};
pub use raw::RawFileWriter;

use utils::chrono_lite_date;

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
