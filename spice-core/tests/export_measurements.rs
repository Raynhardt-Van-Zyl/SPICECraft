use spice_core::{
    analysis::{measure::AnalysisKind, FourierAnalysis, MeasureResult, MeasureType},
    engine::{RunOutput, TransientMeasurementKind, TransientMeasurementResult},
    export::{write_csv, CsvExporter},
};
use std::{f64::consts::TAU, fs, io, path::PathBuf};

fn destination(test: &str) -> (PathBuf, CsvExporter) {
    let path = std::env::temp_dir().join(format!("spice-{test}-{}.csv", std::process::id()));
    let exporter = CsvExporter::new(path.to_str().unwrap());
    (path, exporter)
}

fn check_stream_and_file(test: &str, output: &RunOutput) -> String {
    let mut bytes = Vec::new();
    write_csv(&mut bytes, output).unwrap();
    let (path, exporter) = destination(test);
    exporter.write_output(output).unwrap();
    assert_eq!(fs::read(&path).unwrap(), bytes);
    fs::remove_file(path).unwrap();
    String::from_utf8(bytes).unwrap()
}

fn measurements(last: f64) -> [RunOutput; 2] {
    let pairs = [("Z,peak", -0.0), ("a\"b\r\nc", last)];
    [
        RunOutput::Measurements {
            analysis: AnalysisKind::Ac,
            results: pairs
                .map(|(name, value)| MeasureResult {
                    name: name.into(),
                    measure_type: MeasureType::Max,
                    value,
                })
                .into(),
        },
        RunOutput::TransientMeasurements {
            time_step: 1e-9,
            stop_time: 1e-6,
            results: pairs
                .map(|(name, value)| TransientMeasurementResult {
                    name: name.into(),
                    node: "out".into(),
                    kind: TransientMeasurementKind::Max,
                    value,
                })
                .into(),
        },
    ]
}

#[test]
fn measurements_keep_names_order_and_round_trip_precision() {
    let small = 1e-12_f64.next_up();
    for output in measurements(small) {
        let csv = check_stream_and_file("measurements", &output);
        let last = csv
            .strip_prefix("Name,Value\n\"Z,peak\",-0e0\n\"a\"\"b\r\nc\",")
            .unwrap();
        assert_eq!(
            last.strip_suffix('\n').unwrap().parse::<f64>().unwrap(),
            small
        );
    }
}

fn fourier() -> RunOutput {
    let times: Vec<_> = (0..128).map(|i| f64::from(i) / 128.).collect();
    let values: Vec<_> = times
        .iter()
        .map(|&t| {
            let phase = TAU * t;
            -3. + 2. * phase.cos() + (2. * phase).sin()
        })
        .collect();
    let result = FourierAnalysis::new(1.)
        .num_harmonics(2)
        .try_run_with_signal(&times, &values)
        .unwrap();
    RunOutput::Fourier {
        node: "a,b".into(),
        time_step: 1. / 128.,
        stop_time: times[127],
        sample_count: times.len(),
        result,
    }
}

#[test]
fn fourier_rows_distinguish_peak_combined_ac_rms_and_full_signal_rms() {
    let csv = check_stream_and_file("harmonics", &fourier());
    let mut rows = csv.lines();
    assert_eq!(rows.next(), Some("Harmonic,Frequency (Hz),Peak amplitude (V),Phase (deg),DC (V),THD (%),Combined harmonic RMS (V),Signal RMS (V),Node"));
    for (index, frequency, amplitude, phase) in [("1", 1., 2., 0.), ("2", 2., 1., -90.)] {
        let mut fields = rows
            .next()
            .unwrap()
            .strip_suffix(",\"a,b\"")
            .unwrap()
            .split(',');
        assert_eq!(fields.next(), Some(index));
        for expected in [
            frequency,
            amplitude,
            phase,
            -3.,
            50.,
            2.5_f64.sqrt(),
            11.5_f64.sqrt(),
        ] {
            let actual = fields.next().unwrap().parse::<f64>().unwrap();
            assert!(
                (actual - expected).abs() < 1e-10,
                "got {actual}, expected {expected}"
            );
        }
        assert_eq!(fields.next(), None);
    }
    assert_eq!(rows.next(), None);
}

#[test]
fn malformed_or_nonfinite_results_fail_before_any_output() {
    let (path, exporter) = destination("invalid-spectrum");
    fs::write(&path, "original").unwrap();
    let reject = |output: &RunOutput| {
        let mut bytes = Vec::new();
        assert_eq!(
            write_csv(&mut bytes, output).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
        assert!(bytes.is_empty());
        assert_eq!(
            exporter.write_output(output).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), "original");
    };
    for bad in [f64::INFINITY, f64::NEG_INFINITY, f64::NAN] {
        for output in measurements(bad) {
            reject(&output);
        }
        let mut output = fourier();
        if let RunOutput::Fourier { result, .. } = &mut output {
            result.harmonics[1].phase_degrees = bad;
        }
        reject(&output);
        if let RunOutput::Fourier { result, .. } = &mut output {
            result.harmonics[1].phase_degrees = -90.;
            result.signal_rms = bad;
        }
        reject(&output);
    }
    let mut empty = fourier();
    if let RunOutput::Fourier { result, .. } = &mut empty {
        result.harmonics.clear();
    }
    reject(&empty);
    fs::remove_file(path).unwrap();
}
