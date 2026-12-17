use nalgebra::DVector;
use num_complex::Complex64;
use spice_core::export::CsvExporter;
use std::{fs, io, path::PathBuf};

fn output(name: &str) -> (PathBuf, CsvExporter) {
    let path = std::env::temp_dir().join(format!("spice-{}-{name}.csv", std::process::id()));
    let exporter = CsvExporter::new(path.to_str().unwrap());
    (path, exporter)
}

fn read_output(path: PathBuf) -> String {
    let csv = fs::read_to_string(&path).unwrap();
    fs::remove_file(path).unwrap();
    csv
}

fn check_row(row: &str, expected: &[f64]) {
    let values = row
        .split(',')
        .map(|value| value.parse::<f64>().unwrap().to_bits())
        .collect::<Vec<_>>();
    assert_eq!(
        values,
        expected.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
    );
}

#[test]
fn dc_export_preserves_names_and_values() {
    let (path, exporter) = output("dc");
    let names = ["in", "out", "x", "y", "z"].map(String::from);
    let values = [5.0, 2.5, -0.0, f64::from_bits(1), f64::MAX];
    exporter
        .write_dc_results(&names, &DVector::from_column_slice(&values))
        .unwrap();
    let csv = read_output(path);
    let mut rows = csv.lines();
    assert_eq!(rows.next(), Some("in,out,x,y,z"));
    check_row(rows.next().unwrap(), &values);
    assert_eq!(rows.next(), None);
}

#[test]
fn transient_preserves_adjacent_nanoseconds_and_microvolt_samples() {
    let (path, exporter) = output("transient");
    let times = [1e-9_f64, 1e-9_f64.next_up()];
    let samples = [1.0123456789e-6, -3.7e-11];
    let voltages = samples.map(|value| DVector::from_element(1, value));
    exporter
        .write_transient_results(&times, &["out".into()], &voltages)
        .unwrap();
    let csv = read_output(path);
    let mut rows = csv.lines();
    assert_eq!(rows.next(), Some("Time (s),out"));
    for (time, sample) in times.into_iter().zip(samples) {
        check_row(rows.next().unwrap(), &[time, sample]);
    }
    assert_eq!(rows.next(), None);
}

#[test]
fn ac_export_quotes_entire_headers_and_writes_polar_values() {
    let (path, exporter) = output("polar");
    let frequency = 1.2345678912345;
    let sample = Complex64::new(-3.1e-9, 4.2e-9);
    exporter
        .write_ac_results(
            &[frequency],
            &["a,b".into()],
            &[DVector::from_element(1, sample)],
        )
        .unwrap();
    let csv = read_output(path);
    let mut rows = csv.lines();
    assert_eq!(
        rows.next(),
        Some(r#"Frequency (Hz),"a,b_mag (V)","a,b_phase (deg)""#)
    );
    check_row(
        rows.next().unwrap(),
        &[frequency, sample.norm(), sample.arg().to_degrees()],
    );
    assert_eq!(rows.next(), None);
}

#[test]
fn combined_export_keeps_cartesian_ac_and_escapes_names_in_both_sections() {
    let (path, exporter) = output("combined");
    let sample = Complex64::new(4.1e-10, -3.4e-15);
    exporter
        .write_csv_combined(
            &[1e-13],
            &[3.45e9],
            &["a\"b\r\nc".into()],
            &[DVector::from_element(1, sample)],
            &[DVector::from_element(1, -2.1e-7)],
        )
        .unwrap();
    let csv = read_output(path);
    let (_, ac) = csv
        .split_once(
            "=== AC Analysis ===\nFrequency (Hz),\"a\"\"b\r\nc_Re(V)\",\"a\"\"b\r\nc_Im(V)\"\n",
        )
        .unwrap();
    let (ac, transient) = ac
        .split_once("\n\n=== Transient Analysis ===\nTime (s),\"a\"\"b\r\nc\"\n")
        .unwrap();
    check_row(ac, &[3.45e9, sample.re, sample.im]);
    check_row(transient.strip_suffix('\n').unwrap(), &[1e-13, -2.1e-7]);
}

#[test]
fn shape_errors_do_not_truncate_an_existing_file_or_create_a_new_one() {
    let (path, exporter) = output("invalid");
    let names = ["out".into()];
    let times = [0.0, 1.0];
    let samples = [DVector::zeros(1), DVector::zeros(2)];
    let ac = [DVector::zeros(1)];
    let error = exporter
        .write_dc_results(&names, &DVector::zeros(0))
        .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    assert!(!path.exists());

    fs::write(&path, "original").unwrap();
    for result in [
        exporter.write_dc_results(&names, &samples[1]),
        exporter.write_ac_results(&times, &names, &ac),
        exporter.write_ac_results(&times[..1], &names, &[DVector::zeros(0)]),
        exporter.write_transient_results(&times[..1], &names, &samples),
        exporter.write_transient_results(&times, &names, &samples),
        exporter.write_csv_combined(&times, &times[..1], &names, &ac, &samples),
        exporter.write_csv_combined(&[], &[], &names, &ac, &[]),
    ] {
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::InvalidInput);
    }
    assert_eq!(read_output(path), "original");
}

#[test]
fn empty_node_lists_leave_only_the_axis() {
    let (path, exporter) = output("axis");
    exporter
        .write_ac_results(&[1.0], &[], &[DVector::zeros(0)])
        .unwrap();
    let csv = read_output(path);
    let (header, value) = csv.split_once('\n').unwrap();
    assert_eq!(header, "Frequency (Hz)");
    check_row(value.strip_suffix('\n').unwrap(), &[1.0]);
}

#[cfg(target_os = "linux")]
#[test]
fn buffered_write_failures_are_reported() {
    let exporter = CsvExporter::new("/dev/full");
    assert!(exporter
        .write_dc_results(&["out".into()], &DVector::zeros(1))
        .is_err());
}
