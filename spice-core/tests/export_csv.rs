use nalgebra::DVector;
use spice_core::export::CsvExporter;
use std::fs;

#[test]
fn csv_dc_export_writes_header_and_values() {
    let path = std::env::temp_dir().join("rs_spice_csv_dc_test.csv");
    let exporter = CsvExporter::new(path.to_str().unwrap());
    let node_names = vec!["in".to_string(), "out".to_string()];
    let voltages = DVector::from_vec(vec![5.0, 2.5]);

    exporter.write_dc_results(&node_names, &voltages).unwrap();

    let contents = fs::read_to_string(&path).unwrap();
    let _ = fs::remove_file(path);
    assert!(contents.starts_with("in, out\n"));
    assert!(contents.contains("5.000000, 2.500000"));
}
