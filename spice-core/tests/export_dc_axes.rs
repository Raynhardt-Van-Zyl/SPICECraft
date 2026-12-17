use nalgebra::DVector;
use spice_core::{
    analysis::{DCSweepResult, StepResult, StepType},
    engine::RunOutput,
    export::{write_csv, RawFileWriter},
};
use std::{fs, io, path::PathBuf};

fn destination(test: &str) -> (PathBuf, RawFileWriter) {
    let path = std::env::temp_dir().join(format!("spice-axis-{test}-{}.raw", std::process::id()));
    let writer = RawFileWriter::new(path.to_str().unwrap());
    (path, writer)
}

fn csv(output: &RunOutput) -> String {
    let mut bytes = Vec::new();
    write_csv(&mut bytes, output).unwrap();
    String::from_utf8(bytes).unwrap()
}

#[test]
fn dc_axes_match_between_formats_and_retain_original_case_and_sample_order() {
    let (path, writer) = destination("dc");
    for (name, column, scale) in [
        ("tEmP", "Temperature (degC)", "temp-sweep temp-sweep"),
        ("R1", "\"Resistance (R1, ohm)\"", "res-sweep res-sweep"),
        (
            "X1.x2.rLoad",
            "\"Resistance (X1.x2.rLoad, ohm)\"",
            "res-sweep res-sweep",
        ),
        ("x1.iTail", "Source (x1.iTail)", "i(i-sweep) current"),
        ("Vbias", "Source (Vbias)", "v(v-sweep) voltage"),
        ("TEMP1", "Source (TEMP1)", "TEMP1 notype"),
        ("X1.temp", "Source (X1.temp)", "X1.temp notype"),
    ] {
        let nodes = vec!["out".to_string()];
        let result = DCSweepResult {
            source_name: name.into(),
            source_values: vec![85., 10.],
            node_voltages: vec![DVector::from_element(1, 1.), DVector::from_element(1, -2.)],
        };
        writer.write_dc_sweep_results(&nodes, &result).unwrap();
        let raw = fs::read_to_string(&path).unwrap();
        let (header, data) = raw.split_once("Values:\n").unwrap();
        assert!(
            header.ends_with(&format!("\t0 {scale}\n\t1 v(out) voltage\n")),
            "{header}"
        );
        if name != "tEmP" {
            assert!(header.lines().next().unwrap().contains(name));
        }
        let rows: Vec<_> = data
            .split_whitespace()
            .map(|v| v.parse::<f64>().unwrap())
            .collect();
        assert_eq!(rows, [0., 85., 1., 1., 10., -2.]);
        assert_eq!(
            csv(&RunOutput::DcSweep { nodes, result }),
            format!("{column},out\n8.5e1,1e0\n1e1,-2e0\n")
        );
    }
    fs::remove_file(path).unwrap();
}

#[test]
fn explicitly_typed_step_targets_are_never_reinterpreted_as_dc_designators() {
    let (path, writer) = destination("step");
    for (step_type, column, scale) in [
        (
            StepType::Source {
                name: "rDrive".into(),
            },
            "Source (rDrive)",
            "rDrive",
        ),
        (
            StepType::Param {
                name: "TEMP".into(),
            },
            "Parameter (TEMP)",
            "TEMP",
        ),
    ] {
        let nodes = vec!["out".to_string()];
        let result = StepResult {
            step_type,
            step_values: vec![2.],
            node_voltages: vec![DVector::from_element(1, 3.)],
            measurements: Default::default(),
        };
        writer
            .write_parameter_sweep_results(&nodes, &result)
            .unwrap();
        let raw = fs::read_to_string(&path).unwrap();
        assert!(raw.contains(&format!("\t0 {scale} notype\n")));
        let output = RunOutput::ParameterSweep {
            nodes,
            start: 2.,
            stop: 2.,
            result,
        };
        assert_eq!(csv(&output), format!("{column},out\n2e0,3e0\n"));
    }
    fs::remove_file(path).unwrap();
}

#[test]
fn malformed_resistor_names_never_enter_the_raw_header() {
    let (path, writer) = destination("invalid");
    fs::write(&path, "previous").unwrap();
    let result = DCSweepResult {
        source_name: "X1.Rload\nValues:".into(),
        source_values: vec![1.],
        node_voltages: vec![DVector::zeros(1)],
    };
    let err = writer
        .write_dc_sweep_results(&["out".into()], &result)
        .unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
    assert_eq!(fs::read_to_string(&path).unwrap(), "previous");
    fs::remove_file(path).unwrap();
}
