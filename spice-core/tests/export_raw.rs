use nalgebra::DVector;
use num_complex::Complex64;
use spice_core::{
    engine::{AnalysisRequest, ExportFormat, ExportRequest, SimulationSession},
    export::RawFileWriter,
};
use std::{fs, io, path::PathBuf};

struct Output(PathBuf);

impl Output {
    fn new(test: &str) -> Self {
        Self(std::env::temp_dir().join(format!("spicecraft-{test}-{}.raw", std::process::id())))
    }

    fn writer(&self) -> RawFileWriter {
        RawFileWriter::new(self.0.to_str().unwrap())
    }

    fn read(&self) -> String {
        fs::read_to_string(&self.0).unwrap()
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn points(text: &str, variables: usize, count: usize) -> Vec<Vec<&str>> {
    let (header, data) = text.split_once("Values:\n").unwrap();
    assert!(header.contains(&format!("No. Variables: {variables}\n")));
    assert!(header.contains(&format!("No. Points: {count}\n")));
    let (_, columns) = header.split_once("Variables:\n").unwrap();
    assert_eq!(columns.lines().count(), variables);
    let mut tokens = data.split_whitespace();
    let rows = (0..count)
        .map(|point| {
            assert_eq!(tokens.next().unwrap().parse::<usize>().unwrap(), point);
            (0..variables).map(|_| tokens.next().unwrap()).collect()
        })
        .collect();
    assert_eq!(tokens.next(), None);
    rows
}

fn exact(text: &str, expected: f64) {
    assert_eq!(text.parse::<f64>().unwrap().to_bits(), expected.to_bits());
}

#[test]
fn raw_dc_export_writes_ngspice_style_sections() {
    let path = Output::new("raw-dc");
    let names = ["v(in)".into(), "out".into()];
    let voltages = DVector::from_vec(vec![-0.0, f64::MAX]);
    path.writer().write_dc_results(&names, &voltages).unwrap();
    let text = path.read();
    assert!(text.contains("Plotname: DC Operating Point\nFlags: real\n"));
    assert!(text.contains("\t0 v(in) voltage\n\t1 v(out) voltage\n"));
    let rows = points(&text, 2, 1);
    exact(rows[0][0], -0.0);
    exact(rows[0][1], f64::MAX);
}

#[test]
fn raw_ac_preserves_the_frequency_and_both_components_of_every_phasor() {
    let path = Output::new("raw-ac");
    let frequency = [1.0, 1.0 + f64::EPSILON];
    let data = [
        DVector::from_vec(vec![Complex64::new(-1.0 - f64::EPSILON, f64::from_bits(1))]),
        DVector::from_vec(vec![Complex64::new(1e200, -1e-200)]),
    ];
    path.writer()
        .write_ac_results(&frequency, &["V(out)".into()], &data)
        .unwrap();
    let text = path.read();
    assert!(text.contains("Plotname: AC Analysis\nFlags: complex\n"));
    assert!(text.contains("\t0 frequency frequency\n\t1 v(out) voltage\n"));
    for (i, row) in points(&text, 2, 2).iter().enumerate() {
        let (freq, zero) = row[0].split_once(',').unwrap();
        exact(freq, frequency[i]);
        exact(zero, 0.0);
        let (real, imag) = row[1].split_once(',').unwrap();
        exact(real, data[i][0].re);
        exact(imag, data[i][0].im);
    }
}

#[test]
fn raw_transient_preserves_adjacent_times_and_node_order() {
    let path = Output::new("raw-tran");
    let times = [1e-12_f64, 1e-12_f64.next_up()];
    let data = [
        DVector::from_vec(vec![1.0, -0.0]),
        DVector::from_vec(vec![1.0 + f64::EPSILON, f64::MIN_POSITIVE]),
    ];
    path.writer()
        .write_transient_results(&times, &["z".into(), "X1.a".into()], &data)
        .unwrap();
    let text = path.read();
    assert!(text.contains("Plotname: Transient Analysis\nFlags: real\n"));
    assert!(text.contains("\t0 time time\n\t1 v(z) voltage\n\t2 v(X1.a) voltage\n"));
    for (i, row) in points(&text, 3, 2).iter().enumerate() {
        exact(row[0], times[i]);
        exact(row[1], data[i][0]);
        exact(row[2], data[i][1]);
    }
}

#[test]
fn invalid_plots_leave_existing_contents_untouched() {
    let path = Output::new("raw-invalid");
    fs::write(&path.0, "previous results").unwrap();
    let writer = path.writer();
    let names = ["out".into()];
    let real = DVector::from_vec(vec![1.0]);
    let ac = DVector::from_vec(vec![Complex64::I]);
    let invalid = |result: io::Result<()>| {
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::InvalidInput);
        assert_eq!(path.read(), "previous results");
    };
    invalid(writer.write_dc_results(&[], &DVector::zeros(0)));
    invalid(writer.write_dc_results(&names, &DVector::zeros(2)));
    invalid(writer.write_dc_results(&["out".into(), "V(OUT)".into()], &DVector::zeros(2)));
    for name in ["", "v()", "bad name", "bad\nValues:", "bad\0name"] {
        invalid(writer.write_dc_results(&[name.into()], &real));
    }
    invalid(writer.write_ac_results(&[], &names, &[]));
    invalid(writer.write_ac_results(&[1.0, 2.0], &names, std::slice::from_ref(&ac)));
    invalid(writer.write_ac_results(&[1.0, 2.0], &names, &[ac.clone(), DVector::zeros(2)]));
    invalid(writer.write_transient_results(&[0.0], &names, &[real.clone(), real.clone()]));
    invalid(writer.write_transient_results(
        &[0.0, 1.0],
        &names,
        &[real.clone(), DVector::zeros(0)],
    ));
    for bad in [f64::INFINITY, f64::NEG_INFINITY, f64::NAN] {
        let invalid_voltage = DVector::from_vec(vec![bad]);
        invalid(writer.write_dc_results(&names, &invalid_voltage));
        invalid(writer.write_transient_results(&[0.0], &names, &[invalid_voltage]));
        invalid(writer.write_transient_results(&[bad], &names, std::slice::from_ref(&real)));
        invalid(writer.write_ac_results(&[bad], &names, std::slice::from_ref(&ac)));
        for value in [Complex64::new(0.0, bad), Complex64::new(bad, 0.0)] {
            invalid(writer.write_ac_results(&[1.0], &names, &[DVector::from_vec(vec![value])]));
        }
    }
}

#[test]
fn session_export_describes_unwrapped_circuit_nodes_and_file_size() {
    let path = Output::new("raw-session");
    let mut session =
        SimulationSession::from_netlist("Vin in 0 10\nR1 in out 1k\nR2 out 0 1k\n").unwrap();
    let summary = session
        .export(ExportRequest {
            analysis: AnalysisRequest::OperatingPoint,
            format: ExportFormat::Raw,
            output_path: path.0.to_str().unwrap().to_owned(),
        })
        .unwrap();
    let text = path.read();
    assert_eq!(summary.bytes, text.len() as u64);
    assert!(text.contains("v(out) voltage"));
    let rows = points(&text, 2, 1);
    assert!((rows[0][1].parse::<f64>().unwrap() - 5.0).abs() < 1e-8);
}

#[test]
fn output_errors_propagate_on_open_and_flush() {
    let check = |path: &std::path::Path| {
        let writer = RawFileWriter::new(path.to_str().unwrap());
        assert!(writer
            .write_dc_results(&["out".into()], &DVector::zeros(1))
            .is_err());
    };
    check(&std::env::temp_dir());
    #[cfg(target_os = "linux")]
    if std::path::Path::new("/dev/full").exists() {
        check(std::path::Path::new("/dev/full"));
    }
}
