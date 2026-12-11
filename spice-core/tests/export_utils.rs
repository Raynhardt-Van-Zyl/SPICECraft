use spice_core::export::CsvExporter;
use std::fs;

#[test]
fn combined_csv_export_includes_generated_sections() {
    let path = std::env::temp_dir().join("rs_spice_export_utils_combined.csv");
    let exporter = CsvExporter::new(path.to_str().unwrap());
    let node_names = vec!["out".to_string()];

    exporter
        .write_csv_combined(&[], &[], &node_names, &[], &[])
        .unwrap();

    let contents = fs::read_to_string(&path).unwrap();
    let _ = fs::remove_file(path);
    assert!(contents.contains("=== SPICE Simulation Data Export ==="));
    assert!(contents.contains("Generated:"));
}
