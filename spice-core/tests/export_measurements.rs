use spice_core::{
    analysis::{measure::AnalysisKind, FourierAnalysis, MeasureResult, MeasureType},
    engine::{
        AnalysisRequest, ExportFormat, ExportRequest, RunOutput, SimulationSession,
        TransientMeasurementKind, TransientMeasurementResult,
    },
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

fn check_sweep_report(deck: &str, kind: AnalysisKind, expected: &[(&str, f64)]) {
    let mut session = SimulationSession::from_netlist(deck).unwrap();
    let output = session.run(AnalysisRequest::Infer).unwrap();
    let RunOutput::Measurements { analysis, results } = &output else {
        panic!("expected {kind:?} measurements");
    };
    assert_eq!(*analysis, kind);
    assert_eq!(results.len(), expected.len());
    let csv = check_stream_and_file(&format!("report-{kind:?}"), &output);
    let mut lines = csv.lines();
    assert_eq!(lines.next(), Some("Name,Value"));
    for (result, &(label, value)) in results.iter().zip(expected) {
        let (name, field) = lines.next().unwrap().split_once(',').unwrap();
        assert_eq!(name, label);
        let actual = field.parse::<f64>().unwrap();
        assert_eq!(actual.to_bits(), result.value.to_bits());
        assert!(
            (actual - value).abs() < 2e-8 * value.abs(),
            "{name}: {actual} vs {value}"
        );
    }
    assert_eq!(lines.next(), None);
}

#[test]
fn dc_measurements_export_clipped_statistics_on_a_signed_current_axis() {
    // The load voltage rises from -1.5 to 0.5 V over the requested 2 mA.
    // The integral is in V A, and the crossing coordinate is in amperes.
    check_sweep_report(
        "I1 0 out 0
R1 out 0 1k
.DC I1 -2m 2m 1m
.MEAS DC hi MAX V(out) TO=.5m
.MEAS DC lo MIN V(out) FROM=-1.5m
.MEAS DC range PP V(out) FROM=-1.5m TO=.5m
.MEAS DC mean AVG V(out) FROM=-1.5m TO=.5m
.MEAS DC rms RMS V(out) FROM=-1.5m TO=.5m
.MEAS DC area INTEG V(out) FROM=-1.5m TO=.5m
.MEAS DC crossing WHEN V(out)=-.5 RISE=1
.END",
        AnalysisKind::Dc,
        &[
            ("hi", 0.5),
            ("lo", -1.5),
            ("range", 2.),
            ("mean", -0.5),
            ("rms", (7.0_f64 / 12.).sqrt()),
            ("area", -1e-3),
            ("crossing", -5e-4),
        ],
    );
}

#[test]
fn ac_measurements_export_statistics_and_interpolate_projected_samples_in_hertz() {
    // A 1 kHz pole gives H=1, 0.5-0.5j, 0.2-0.4j at the three samples.
    // Between 500 and 1500 Hz the real trace passes through 0.75, 0.5,
    // 0.35. The imaginary trace passes through -0.25, -0.5, -0.45.
    let deck = format!(
        "V1 in 0 AC 1
R1 in out 100
C1 out 0 {}
.AC LIN 3 0 2k
.MEAS AC hi MAX VR(out) FROM=500
.MEAS AC lo MIN VR(out) TO=1.5k
.MEAS AC range PP VI(out)
.MEAS AC mean AVG VR(out) FROM=500 TO=1.5k
.MEAS AC rms RMS VR(out) FROM=500 TO=1.5k
.MEAS AC area INTEG VI(out) FROM=500 TO=1.5k
.MEAS AC cutoff WHEN VR(out)=.35 FALL=1
.MEAS AC imag FIND VI(out) WHEN VR(out)=.35 FALL=1
.MEAS AC amplitude FIND VM(out) AT=1.5k
.END",
        1. / (TAU * 100. * 1000.)
    );
    check_sweep_report(
        &deck,
        AnalysisKind::Ac,
        &[
            ("hi", 0.75),
            ("lo", 0.35),
            ("range", 0.5),
            ("mean", 0.525),
            ("rms", (1.735_f64 / 6.).sqrt()),
            ("area", -425.),
            ("cutoff", 1500.),
            ("imag", -0.45),
            (
                "amplitude",
                (1. / 2.0_f64.sqrt() + 1. / 5.0_f64.sqrt()) / 2.,
            ),
        ],
    );
}

#[test]
fn failed_sweep_measurements_preserve_the_existing_session_export() {
    let (path, _) = destination("sweep-measurement-errors");
    fs::write(&path, "previous report").unwrap();
    for directives in [
        ".AC LIN 3 0 1k\n.MEAS AC ok MAX VM(a)\n.MEAS AC bad MIN VDB(a,a)",
        ".DC Va -1 1 1\n.MEAS DC ok MIN V(a)\n.MEAS DC bad WHEN V(a)=2",
        ".DC Va -1 1 1 R1 1k 2k 1k\n.MEAS DC ambiguous MAX V(a)",
    ] {
        let deck = format!("Va a 0 AC 1\nR1 a 0 1k\n{directives}\n");
        let mut session = SimulationSession::from_netlist(&deck).unwrap();
        let request = ExportRequest {
            analysis: AnalysisRequest::Infer,
            format: ExportFormat::Csv,
            output_path: path.to_str().unwrap().into(),
        };
        assert!(session.export(request).is_err(), "{deck}");
        assert_eq!(fs::read_to_string(&path).unwrap(), "previous report");
    }
    fs::remove_file(path).unwrap();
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
