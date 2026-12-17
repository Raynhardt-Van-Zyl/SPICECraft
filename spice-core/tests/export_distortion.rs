use spice_core::{
    analysis::DistoResult,
    engine::{AnalysisRequest, ExportFormat, ExportRequest, RunOutput, SimulationSession},
    export::{write_csv, CsvExporter},
};
use std::{f64::consts::TAU, fs, io};

const HEADER: &str = "Reference node,Frequency (Hz),H2 peak (V),H2 (dB),H3 peak (V),H3 (dB),Total distortion (%),Total distortion (dB)";

fn csv(output: &RunOutput) -> String {
    let mut stream = Vec::new();
    write_csv(&mut stream, output).unwrap();
    String::from_utf8(stream).unwrap()
}

#[test]
fn exported_diode_sweep_matches_the_engine_in_peak_volts_percent_and_db() {
    let mut session = SimulationSession::from_netlist(
        ".TITLE loaded diode\nV1 in 0 DC 0.9 AC 1m\nR1 in out 1k\nC1 out 0 10n\nD1 out 0 DM\n.MODEL DM D IS=1e-14 N=1.15\n",
    ).unwrap();
    let analysis = AnalysisRequest::Distortion {
        start: 100.,
        stop: 10_000.,
        points: 3,
        reference_signal: "out".into(),
    };
    let output = session.run(analysis.clone()).unwrap();
    let text = csv(&output);
    let path = std::env::temp_dir().join(format!("spice-disto-{}.csv", std::process::id()));
    session
        .export(ExportRequest {
            analysis,
            format: ExportFormat::Csv,
            output_path: path.to_str().unwrap().into(),
        })
        .unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), text);
    fs::remove_file(path).unwrap();

    let RunOutput::Distortion { results, .. } = output else {
        unreachable!()
    };
    let mut lines = text.lines();
    assert_eq!(lines.next(), Some(HEADER));
    assert_eq!(results.len(), 3);
    for sample in results {
        let row = lines.next().unwrap().strip_prefix("out,").unwrap();
        let values: Vec<_> = row.split(',').map(|v| v.parse::<f64>().unwrap()).collect();
        assert_eq!(
            values,
            [
                sample.frequency,
                sample.second_harmonic_amplitude,
                sample.second_harmonic_dB,
                sample.third_harmonic_amplitude,
                sample.third_harmonic_dB,
                sample.total_distortion_percent,
                sample.total_distortion_dB,
            ]
        );
        assert!(values[1] > 0. && values[3] > 0.);
        assert!((values[6] - 20. * (values[5] / 100.).log10()).abs() < 1e-10);
    }
    assert!(lines.next().is_none());
}

#[test]
fn a_linear_circuit_exports_explicit_negative_infinity_for_zero_distortion() {
    let mut session = SimulationSession::from_netlist("V1 out 0 AC 1\nR1 out 0 1k\n").unwrap();
    let output = session
        .run(AnalysisRequest::Distortion {
            start: 1000.,
            stop: 1000.,
            points: 1,
            reference_signal: "out".into(),
        })
        .unwrap();
    assert_eq!(
        csv(&output),
        format!("{HEADER}\nout,1e3,0e0,-inf,0e0,-inf,0e0,-inf\n")
    );
}

fn sample() -> DistoResult {
    DistoResult {
        frequency: 2.,
        omega: 2. * TAU,
        second_harmonic_amplitude: 0.01,
        second_harmonic_dB: -40.,
        third_harmonic_amplitude: -0.0,
        third_harmonic_dB: f64::NEG_INFINITY,
        total_distortion_percent: 1.,
        total_distortion_dB: -40.,
    }
}

fn sweep(points: usize, last: DistoResult) -> RunOutput {
    RunOutput::Distortion {
        start: 1.,
        stop: 2.,
        points,
        reference_signal: "out,1".into(),
        results: vec![
            DistoResult {
                frequency: 1.,
                omega: TAU,
                ..sample()
            },
            last,
        ],
    }
}

#[test]
fn a_zero_percent_from_underflow_can_still_have_a_finite_db_level() {
    let tiny = DistoResult {
        second_harmonic_amplitude: 1e-300,
        second_harmonic_dB: -8000.,
        total_distortion_percent: 0.,
        total_distortion_dB: -8000.,
        ..sample()
    };
    let output = csv(&sweep(2, tiny));
    let mut rows = output.lines().skip(1);
    assert_eq!(
        rows.next(),
        Some("\"out,1\",1e0,1e-2,-4e1,-0e0,-inf,1e0,-4e1")
    );
    assert_eq!(
        rows.next(),
        Some("\"out,1\",2e0,1e-300,-8e3,-0e0,-inf,0e0,-8e3")
    );
}

#[test]
fn invalid_counts_or_late_nonfinite_levels_do_not_touch_the_destination() {
    let path = std::env::temp_dir().join(format!("spice-invalid-disto-{}.csv", std::process::id()));
    fs::write(&path, "previous").unwrap();
    let writer = CsvExporter::new(path.to_str().unwrap());
    let reject = |output: RunOutput| {
        let mut stream = Vec::new();
        let error = write_csv(&mut stream, &output).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        assert!(stream.is_empty());
        let error = writer.write_output(&output).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        assert_eq!(fs::read_to_string(&path).unwrap(), "previous");
    };
    reject(sweep(1, sample()));
    reject(sweep(3, sample()));
    let invalid: &[fn(&mut DistoResult)] = &[
        |s| s.frequency = f64::INFINITY,
        |s| s.omega = f64::NAN,
        |s| s.second_harmonic_amplitude = f64::NEG_INFINITY,
        |s| s.second_harmonic_dB = f64::NEG_INFINITY,
        |s| s.third_harmonic_amplitude = f64::NAN,
        |s| s.third_harmonic_dB = f64::INFINITY,
        |s| s.third_harmonic_dB = f64::NAN,
        |s| s.total_distortion_percent = f64::NAN,
        |s| s.total_distortion_dB = f64::INFINITY,
        |s| s.total_distortion_dB = f64::NEG_INFINITY,
    ];
    for change in invalid {
        let mut point = sample();
        change(&mut point);
        reject(sweep(2, point));
    }
    fs::remove_file(path).unwrap();
}
