use nalgebra::DVector;
use num_complex::Complex64;
use spice_core::{
    analysis::{
        ACResult, ACSweepMode, DCSweepResult, NoiseResult, PZResult, StepResult, StepType,
        TFResult, TransientResult,
    },
    engine::{AnalysisRequest, RunOutput, SimulationSession},
    export::{write_csv, CsvExporter},
};
use std::{fs, io};

fn csv(output: &RunOutput) -> String {
    let mut bytes = Vec::new();
    write_csv(&mut bytes, output).unwrap();
    String::from_utf8(bytes).unwrap()
}

#[test]
fn streamed_and_saved_engine_results_match_analysis_specific_exports() {
    let mut session = SimulationSession::from_netlist(
        ".TITLE CSV\nV1 in 0 DC 1 AC 1\nR1 in out 1k\nR2 out 0 1k\n.END\n",
    )
    .unwrap();
    let path = std::env::temp_dir().join(format!("spice-run-export-{}.csv", std::process::id()));
    let exporter = CsvExporter::new(path.to_str().unwrap());
    for request in [
        AnalysisRequest::OperatingPoint,
        AnalysisRequest::Ac {
            start: 1.,
            stop: 2.,
            points: 2,
            sweep_mode: ACSweepMode::Linear,
        },
        AnalysisRequest::Transient {
            time_step: 1e-9,
            stop_time: 2e-9,
        },
    ] {
        let output = session.run(request).unwrap();
        let streamed = csv(&output);
        exporter.write_output(&output).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), streamed);
        fs::remove_file(&path).unwrap();
        match output {
            RunOutput::OperatingPoint { nodes, voltages } => {
                exporter.write_dc_results(&nodes, &voltages)
            }
            RunOutput::Ac { nodes, results, .. } => {
                let (frequencies, voltages): (Vec<_>, Vec<_>) = results
                    .into_iter()
                    .map(|point| (point.frequency, point.voltages))
                    .unzip();
                exporter.write_ac_results(&frequencies, &nodes, &voltages)
            }
            RunOutput::Transient { nodes, result, .. } => {
                exporter.write_transient_results(&result.time_points, &nodes, &result.voltages)
            }
            _ => unreachable!(),
        }
        .unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), streamed);
        fs::remove_file(&path).unwrap();
    }
}

#[test]
fn sweep_axes_are_named_and_keep_the_original_point_order() {
    let dc = RunOutput::DcSweep {
        nodes: vec!["out".into()],
        result: DCSweepResult {
            source_name: "V,1".into(),
            source_values: vec![2., -1.],
            node_voltages: vec![DVector::from_element(1, 1.), DVector::from_element(1, -0.5)],
        },
    };
    assert_eq!(csv(&dc), "\"Source (V,1)\",out\n2e0,1e0\n-1e0,-5e-1\n");

    for (step_type, axis) in [
        (StepType::Source { name: "I1".into() }, "Source (I1)"),
        (
            StepType::Param {
                name: "RVAL".into(),
            },
            "Parameter (RVAL)",
        ),
        (StepType::Temp, "Temperature (degC)"),
    ] {
        let output = RunOutput::ParameterSweep {
            nodes: vec!["out".into()],
            start: 12.,
            stop: 12.,
            result: StepResult {
                step_type,
                step_values: vec![12.],
                node_voltages: vec![DVector::from_element(1, 1e-8)],
                measurements: Default::default(),
            },
        };
        assert_eq!(csv(&output), format!("{axis},out\n1.2e1,1e-8\n"));
    }
}

#[test]
fn transfer_noise_and_roots_have_explicit_units_and_data_columns() {
    let tf = RunOutput::TransferFunction {
        result: TFResult {
            gain: -1.5,
            input_impedance: 1000.,
            output_impedance: 0.,
            input_source: "V,1".into(),
            output_node: "a\"b".into(),
        },
    };
    assert_eq!(csv(&tf), "Input source,Output node,Gain,Input impedance (ohm),Output impedance (ohm)\n\"V,1\",\"a\"\"b\",-1.5e0,1e3,0e0\n");
    let noise = RunOutput::Noise {
        start: 10.,
        stop: 10.,
        points: 1,
        output_node: "out".into(),
        ref_node: "0".into(),
        results: vec![NoiseResult {
            frequency: 10.,
            total_noise: 4.2e-9,
            noise_spectral_density: 4.2e-9,
            contributions: vec![],
        }],
    };
    assert_eq!(
        csv(&noise),
        "Frequency (Hz),Output noise (V/sqrt(Hz))\n1e1,4.2e-9\n"
    );

    let roots = RunOutput::PoleZero {
        result: PZResult {
            pole_real: vec![-1., -1.],
            pole_imag: vec![2., -2.],
            zero_real: vec![0.],
            zero_imag: vec![0.],
        },
    };
    assert_eq!(
        csv(&roots),
        "Type,Real (rad/s),Imaginary (rad/s)\npole,-1e0,2e0\npole,-1e0,-2e0\nzero,0e0,0e0\n"
    );
}

#[test]
fn invalid_data_and_unsupported_outputs_do_not_touch_files_or_streams() {
    let path = std::env::temp_dir().join(format!("spice-invalid-run-{}.csv", std::process::id()));
    let exporter = CsvExporter::new(path.to_str().unwrap());
    fs::write(&path, "original").unwrap();
    let ac = |points, value| RunOutput::Ac {
        nodes: vec!["out".into()],
        start: 1.,
        stop: 1.,
        points,
        sweep_mode: ACSweepMode::Linear,
        results: vec![ACResult {
            frequency: 1.,
            omega: std::f64::consts::TAU,
            voltages: DVector::from_element(1, Complex64::new(value, value)),
            branch_currents: Default::default(),
        }],
    };
    for output in [
        ac(1, f64::MAX), // Both components are finite but their magnitude overflows.
        ac(2, 1.),       // Only one row for two declared frequencies.
        RunOutput::OperatingPoint {
            nodes: vec!["out".into()],
            voltages: DVector::from_element(1, f64::NAN),
        },
        RunOutput::Transient {
            nodes: vec!["out".into()],
            time_step: 1.,
            stop_time: 1.,
            result: TransientResult {
                time_points: vec![0., f64::INFINITY],
                voltages: vec![DVector::zeros(1); 2],
            },
        },
        RunOutput::PoleZero {
            result: PZResult {
                pole_real: vec![1.],
                pole_imag: vec![0.],
                zero_real: vec![2.],
                zero_imag: vec![],
            },
        },
        RunOutput::Distortion {
            start: 1.,
            stop: 1.,
            points: 1,
            reference_signal: "out".into(),
            results: vec![],
        },
    ] {
        let mut bytes = Vec::new();
        let error = write_csv(&mut bytes, &output).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        assert!(bytes.is_empty());
        let error = exporter.write_output(&output).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        assert_eq!(fs::read_to_string(&path).unwrap(), "original");
    }
    fs::remove_file(path).unwrap();
}

#[test]
fn write_and_flush_errors_reach_the_caller() {
    struct FlushError;
    impl io::Write for FlushError {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            Ok(data.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Err(io::ErrorKind::BrokenPipe.into())
        }
    }

    let output = RunOutput::OperatingPoint {
        nodes: vec!["out".into()],
        voltages: DVector::zeros(1),
    };
    let mut limited = [0_u8; 4];
    assert_eq!(
        write_csv(&mut limited.as_mut_slice(), &output)
            .unwrap_err()
            .kind(),
        io::ErrorKind::WriteZero
    );
    assert_eq!(
        write_csv(&mut FlushError, &output).unwrap_err().kind(),
        io::ErrorKind::BrokenPipe
    );
}
