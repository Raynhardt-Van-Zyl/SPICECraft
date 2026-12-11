use nalgebra::DVector;
use spice_core::export::RawFileWriter;
use std::fs;

#[test]
fn raw_dc_export_writes_ngspice_style_sections() {
    let path = std::env::temp_dir().join("rs_spice_raw_dc_test.raw");
    let writer = RawFileWriter::new(path.to_str().unwrap());
    let node_names = vec!["v(in)".to_string(), "v(out)".to_string()];
    let voltages = DVector::from_vec(vec![1.0, 0.5]);

    writer.write_dc_results(&node_names, &voltages).unwrap();

    let contents = fs::read_to_string(&path).unwrap();
    let _ = fs::remove_file(path);
    assert!(contents.contains("Plotname: DC Operating Point"));
    assert!(contents.contains("No. Variables: 2"));
    assert!(contents.contains("\t0 v(in)"));
    assert!(contents.contains("\t1 v(out)"));
}
