use nalgebra::DVector;
use spice_core::{
    analysis::NestedDCSweepResult,
    engine::{AnalysisRequest, ExportFormat, ExportRequest, RunOutput, SimulationSession},
    export::{write_csv, CsvExporter, RawFileWriter},
};
use std::{fs, io, path::PathBuf};

fn destination(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("spice-nested-dc-{name}-{}", std::process::id()))
}

// Both files should reproduce the same grid and voltages exactly, including
// signed zeros and adjacent representable coordinates.
fn check_rows(csv: &str, raw: &str, expected: &[[f64; 3]]) {
    let mut csv_rows = csv.lines().skip(1);
    let mut tokens = raw.split_once("Values:\n").unwrap().1.split_whitespace();
    for (index, row) in expected.iter().enumerate() {
        assert_eq!(tokens.next().unwrap().parse::<usize>().unwrap(), index);
        let mut fields = csv_rows.next().unwrap().split(',');
        for number in row {
            for field in [fields.next(), tokens.next()] {
                assert_eq!(
                    field.unwrap().parse::<f64>().unwrap().to_bits(),
                    number.to_bits()
                );
            }
        }
        assert!(fields.next().is_none());
    }
    assert!(csv_rows.next().is_none());
    assert!(tokens.next().is_none());
}

#[test]
fn session_exports_the_inner_grid_first_for_each_outer_trial() {
    let path = destination("session");
    let mut session = SimulationSession::from_netlist(
        "Iload 0 out 1m\nRload out 0 1k\n.dc Iload 1m -1m -1m Rload 1k 2k 1k\n.end\n",
    )
    .unwrap();
    let RunOutput::NestedDcSweep { result, .. } = session.run(AnalysisRequest::Infer).unwrap()
    else {
        panic!("expected nested DC sweep");
    };
    let mut expected = Vec::new();
    for resistance in [1000., 2000.] {
        for current in [1e-3, 0., -1e-3] {
            let voltage = result.node_voltages[expected.len()][0];
            assert!((voltage - current * resistance).abs() < 1e-8);
            expected.push([current, resistance, voltage]);
        }
    }
    let [csv, raw] = [ExportFormat::Csv, ExportFormat::Raw].map(|format| {
        let summary = session
            .export(ExportRequest {
                analysis: AnalysisRequest::Infer,
                format,
                output_path: path.to_str().unwrap().into(),
            })
            .unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert_eq!(summary.bytes, text.len() as u64);
        text
    });
    fs::remove_file(path).unwrap();
    assert!(
        csv.starts_with("\"Current (Iload, A)\",\"Resistance (Rload, ohm)\",out\n"),
        "{csv}"
    );
    assert!(raw.contains("No. Variables: 3\nNo. Points: 6\nVariables:\n\t0 i(Iload-sweep) current\n\t1 Rload-sweep res-sweep\n\t2 v(out) voltage\n"), "{raw}");
    check_rows(&csv, &raw, &expected);
}

fn grid() -> NestedDCSweepResult {
    NestedDCSweepResult {
        inner_name: "X1.vBias".into(),
        outer_name: "Vdrive".into(),
        inner_values: vec![1e-9_f64.next_up(), 1e-9],
        outer_values: vec![-0., -40.],
        node_voltages: [1e-12, 2., -0., -3.]
            .map(|v| DVector::from_element(1, v))
            .into(),
    }
}

#[test]
fn same_type_axes_and_temperature_retain_distinct_labels_and_exact_values() {
    let path = destination("labels");
    let writer = RawFileWriter::new(path.to_str().unwrap());
    for (outer, csv_axis, raw_axis) in [
        (
            "Vdrive",
            "\"Voltage (Vdrive, V)\"",
            "v(Vdrive-sweep) voltage",
        ),
        ("TeMp", "Temperature (degC)", "temp-sweep temp-sweep"),
    ] {
        let nodes = vec!["out".into()];
        let result = NestedDCSweepResult {
            outer_name: outer.into(),
            ..grid()
        };
        writer
            .write_nested_dc_sweep_results(&nodes, &result)
            .unwrap();
        let raw = fs::read_to_string(&path).unwrap();
        let mut csv = Vec::new();
        write_csv(&mut csv, &RunOutput::NestedDcSweep { nodes, result }).unwrap();
        let csv = String::from_utf8(csv).unwrap();
        assert!(csv.starts_with(&format!("\"Voltage (X1.vBias, V)\",{csv_axis},out\n")));
        assert!(raw.contains(&format!("\t0 v(X1.vBias-sweep) voltage\n\t1 {raw_axis}\n")));
        check_rows(
            &csv,
            &raw,
            &[
                [1e-9_f64.next_up(), -0., 1e-12],
                [1e-9, -0., 2.],
                [1e-9_f64.next_up(), -40., -0.],
                [1e-9, -40., -3.],
            ],
        );
    }
    fs::remove_file(path).unwrap();
}

#[test]
fn raw_coordinate_suffixes_cannot_shadow_a_node_or_each_other() {
    let path = destination("collision");
    let writer = RawFileWriter::new(path.to_str().unwrap());
    let result = NestedDCSweepResult {
        inner_name: "R1".into(),
        outer_name: "r1-sweep".into(),
        inner_values: vec![100., 200.],
        outer_values: vec![10., 20.],
        ..grid()
    };
    writer
        .write_nested_dc_sweep_results(&["R1-SWEEP".into()], &result)
        .unwrap();
    let raw = fs::read_to_string(&path).unwrap();
    fs::remove_file(path).unwrap();
    assert!(raw.contains(
        "\t0 R1-sweep-sweep res-sweep\n\t1 r1-sweep-sweep-sweep res-sweep\n\t2 v(R1-SWEEP) voltage\n"
    ), "{raw}");
}

#[test]
fn malformed_grids_fail_before_any_file_or_stream_is_modified() {
    let path = destination("invalid");
    fs::write(&path, "saved").unwrap();
    let csv = CsvExporter::new(path.to_str().unwrap());
    let raw = RawFileWriter::new(path.to_str().unwrap());
    let check = |error: io::Error| {
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        assert_eq!(fs::read_to_string(&path).unwrap(), "saved");
    };
    let invalid = |change: fn(&mut NestedDCSweepResult)| {
        let mut result = grid();
        change(&mut result);
        let nodes = vec!["out".into()];
        check(
            raw.write_nested_dc_sweep_results(&nodes, &result)
                .unwrap_err(),
        );
        let output = RunOutput::NestedDcSweep { nodes, result };
        check(csv.write_output(&output).unwrap_err());
        let mut stream = Vec::new();
        check(write_csv(&mut stream, &output).unwrap_err());
        assert!(stream.is_empty());
    };
    invalid(|s| s.inner_name.clear());
    invalid(|s| s.outer_name = "x1.VBIAS".into());
    invalid(|s| s.inner_values.clear());
    invalid(|s| s.outer_values.push(2.));
    invalid(|s| s.node_voltages.truncate(3));
    invalid(|s| s.node_voltages[3] = DVector::zeros(2));
    invalid(|s| s.inner_values[1] = f64::INFINITY);
    invalid(|s| s.outer_values[1] = f64::NAN);
    invalid(|s| s.node_voltages[3][0] = f64::NEG_INFINITY);
    fs::remove_file(path).unwrap();
}
