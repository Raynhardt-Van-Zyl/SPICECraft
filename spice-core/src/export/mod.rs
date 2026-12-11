mod csv;
mod raw;
mod utils;

pub use csv::CsvExporter;
pub use raw::RawFileWriter;

use utils::chrono_lite_date;

#[cfg(test)]
use nalgebra::DVector;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_csv_exporter_dc() {
        let exporter = CsvExporter::new("/tmp/test_dc.csv");
        let node_names = vec!["V1".to_string(), "V2".to_string()];
        let voltages = DVector::from_vec(vec![1.0, 2.0, 3.0]);
        let result = exporter.write_dc_results(&node_names, &voltages);
        assert!(result.is_ok());
    }
}
