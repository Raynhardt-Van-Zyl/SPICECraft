use nalgebra::DVector;
use spice_core::{
    analysis::{DCSweepResult, StepResult, StepType},
    export::RawFileWriter,
};
use std::{fs, io, path::PathBuf};

fn destination(test: &str) -> (PathBuf, RawFileWriter) {
    let path = std::env::temp_dir().join(format!(
        "spicecraft-raw-sweep-{test}-{}.raw",
        std::process::id()
    ));
    let writer = RawFileWriter::new(path.to_str().unwrap());
    (path, writer)
}

fn check_plot(raw: &str, axis: &str, scale: &[f64], samples: &[DVector<f64>]) {
    let (header, data) = raw.split_once("Values:\n").unwrap();
    assert!(header.ends_with(&format!(
        "Plotname: DC transfer characteristic\nFlags: real\nNo. Variables: 2\nNo. Points: {}\nVariables:\n\t0 {axis}\n\t1 v(out) voltage\n",
        scale.len(),
    )));
    let mut tokens = data.split_whitespace();
    for (i, &value) in scale.iter().enumerate() {
        assert_eq!(tokens.next().unwrap().parse::<usize>().unwrap(), i);
        for expected in [value, samples[i][0]] {
            assert_eq!(
                tokens.next().unwrap().parse::<f64>().unwrap().to_bits(),
                expected.to_bits()
            );
        }
    }
    assert!(tokens.next().is_none());
}

#[test]
fn source_sweeps_preserve_target_units_and_descending_points() {
    let (path, writer) = destination("source");
    for (name, axis) in [
        ("Vin", "v(v-sweep) voltage"),
        ("iLoad", "i(i-sweep) current"),
        ("X1.X2.vBias", "v(v-sweep) voltage"),
        ("drive", "drive notype"),
    ] {
        let result = DCSweepResult {
            source_name: name.into(),
            source_values: vec![1e-9_f64.next_up(), 1e-9, -0.0, -1e-9],
            node_voltages: [1., 2., 3., -4.]
                .map(|v| DVector::from_element(1, v))
                .into(),
        };
        writer
            .write_dc_sweep_results(&["out".into()], &result)
            .unwrap();
        let raw = fs::read_to_string(&path).unwrap();
        assert!(raw.starts_with(&format!("Title: DC Source Sweep ({name}) Results\n")));
        check_plot(&raw, axis, &result.source_values, &result.node_voltages);
    }
    fs::remove_file(path).unwrap();
}

#[test]
fn step_plots_keep_repeated_unsorted_temperatures_and_arbitrary_parameter_units() {
    let (path, writer) = destination("step");
    for (step_type, axis) in [
        (StepType::Temp, "temp-sweep temp-sweep"),
        (
            StepType::Param {
                name: "RValue".into(),
            },
            "RValue notype",
        ),
        (StepType::Param { name: "OUT".into() }, "OUT-sweep notype"),
        (StepType::Source { name: "I1".into() }, "i(i-sweep) current"),
    ] {
        let result = StepResult {
            step_type,
            step_values: vec![85., -40., 27., 85.],
            node_voltages: [1e-10, -1e-12, 0., 1e-10]
                .map(|v| DVector::from_element(1, v))
                .into(),
            measurements: Default::default(),
        };
        writer
            .write_parameter_sweep_results(&["V(out)".into()], &result)
            .unwrap();
        check_plot(
            &fs::read_to_string(&path).unwrap(),
            axis,
            &result.step_values,
            &result.node_voltages,
        );
    }
    fs::remove_file(path).unwrap();
}

#[test]
fn invalid_sweeps_do_not_modify_previous_results() {
    let (path, writer) = destination("invalid");
    fs::write(&path, "saved").unwrap();
    let check = |result: io::Result<()>| {
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::InvalidInput);
        assert_eq!(fs::read_to_string(&path).unwrap(), "saved");
    };
    let nodes = ["out".into()];
    let mut dc = DCSweepResult {
        source_name: "V1".into(),
        source_values: vec![1., 2.],
        node_voltages: vec![DVector::zeros(1); 2],
    };
    check(writer.write_dc_sweep_results(&["V-SWEEP".into()], &dc));
    for name in ["", "V1\nValues:", "V 1", "I1\0"] {
        dc.source_name = name.into();
        check(writer.write_dc_sweep_results(&nodes, &dc));
    }
    dc.source_name = "V1".into();
    dc.source_values[1] = f64::INFINITY;
    check(writer.write_dc_sweep_results(&nodes, &dc));
    dc.source_values.pop();
    check(writer.write_dc_sweep_results(&nodes, &dc));
    let mut step = StepResult {
        step_type: StepType::Param {
            name: "bad\tname".into(),
        },
        step_values: vec![1., 2.],
        node_voltages: dc.node_voltages,
        measurements: Default::default(),
    };
    check(writer.write_parameter_sweep_results(&nodes, &step));
    step.step_type = StepType::Temp;
    step.node_voltages[1][0] = f64::NAN;
    check(writer.write_parameter_sweep_results(&nodes, &step));
    step.node_voltages[1] = DVector::zeros(2);
    check(writer.write_parameter_sweep_results(&nodes, &step));
    fs::remove_file(path).unwrap();
}

#[test]
fn session_exports_signed_current_and_temperature_sweeps() {
    use spice_core::engine::{
        AnalysisRequest, ExportFormat, ExportRequest, ParameterSweepKind, RunOutput,
        SimulationSession,
    };

    let (path, _) = destination("session");
    let mut session = SimulationSession::from_netlist(
        ".TITLE load\nI1 0 out 1\nR1 out 0 1\n.DC I1 1 -1 -0.75\n.END\n",
    )
    .unwrap();
    for (analysis, axis, scale, expected) in [
        (
            AnalysisRequest::Infer,
            "i(i-sweep) current",
            [1., 0.25, -0.5],
            [1., 0.25, -0.5],
        ),
        (
            AnalysisRequest::ParameterSweep {
                sweep: ParameterSweepKind::Temperature,
                start: 85.,
                stop: -35.,
                points: 3,
            },
            "temp-sweep temp-sweep",
            [85., 25., -35.],
            [1.; 3],
        ),
    ] {
        let samples = match session.run(analysis.clone()).unwrap() {
            RunOutput::DcSweep { result, .. } => result.node_voltages,
            RunOutput::ParameterSweep { result, .. } => result.node_voltages,
            other => panic!("unexpected result {other:?}"),
        };
        // The solver adds a small shunt conductance. Export must retain
        // the resulting voltage exactly, including this correction.
        for (row, ideal) in samples.iter().zip(expected) {
            assert!((row[0] - ideal).abs() < 1e-9);
        }
        let summary = session
            .export(ExportRequest {
                analysis,
                format: ExportFormat::Raw,
                output_path: path.to_str().unwrap().into(),
            })
            .unwrap();
        let raw = fs::read_to_string(&path).unwrap();
        assert_eq!(summary.bytes, raw.len() as u64);
        check_plot(&raw, axis, &scale, &samples);
    }
    fs::remove_file(path).unwrap();
}
